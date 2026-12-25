//! On-screen robot controls: one translucent widget per bound key.
//!
//! The surface only exists while a robot is being driven (the simulation calls [`demand`]).
//! Widgets press the same native keys the robot is bound to, so the simulation, the network
//! and the AI see exactly what a keyboard would produce. Layouts are stored per robot in the
//! client-local settings directory, never inside the game data.
use arena_core::robot::RobotDefinition;
use arena_input::{Editor, HoldZone, Layout, Px, Role, Spec, Tracker, resolve, store};
use bevy::prelude::*;
use ra2_formats::bot_input::BotInput;
use std::{collections::BTreeSet, path::PathBuf, sync::Mutex};

/// Who owns a finger that went down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    /// Falls through to the emulated mouse.
    Mouse,
    Widget,
    Edit,
    Zone,
    /// The always-available menu button.
    Menu,
    /// The floating drive stick.
    Stick,
}

struct Demand {
    hash: u64,
    name: String,
    specs: Vec<Spec>,
    seen: bool,
    drive: Option<super::drive::DriveMap>,
    body: Option<Entity>,
}

static DEMAND: Mutex<Demand> = Mutex::new(Demand {
    hash: 0,
    name: String::new(),
    specs: Vec::new(),
    seen: false,
    drive: None,
    body: None,
});

/// Called every frame by code that feeds the robot's controls from keys. No-op off mobile.
#[cfg(mobile)]
pub fn demand(
    robot: &RobotDefinition,
    rig: Option<&arena_core::mechanism::Rig>,
    body: Option<Entity>,
) {
    let hash = signature(robot) ^ u64::from(rig.is_some());
    let Ok(mut d) = DEMAND.lock() else {
        return;
    };
    if d.hash != hash || d.name != robot.name || d.body != body {
        d.hash = hash;
        d.name = robot.name.clone();
        d.drive = rig.and_then(|rig| super::drive::DriveMap::new(robot, rig));
        // The stick replaces the buttons that only exist to steer.
        let hidden = d.drive.as_ref().map(|m| m.codes()).unwrap_or_default();
        d.specs = specs(robot)
            .into_iter()
            .filter(|s| !hidden.contains(&s.code))
            .collect();
    }
    d.body = body;
    d.seen = true;
}

/// Analog key levels (native code -> 0..1) from touch widgets, read where keyboard keys are
/// sampled: a key is simply the discrete special case of an analog input.
#[cfg(mobile)]
static ANALOG: Mutex<Vec<(i32, f32)>> = Mutex::new(Vec::new());

#[cfg(mobile)]
pub fn set_analog(levels: &[(i32, f32)]) {
    if let Ok(mut a) = ANALOG.lock()
        && a.as_slice() != levels
    {
        a.clear();
        a.extend_from_slice(levels);
    }
}

/// Analog level of a native key code; always 0 where there is no touch layer.
#[cfg(mobile)]
pub fn analog(code: i32) -> f32 {
    ANALOG
        .lock()
        .map(|a| {
            a.iter()
                .filter(|(c, _)| *c == code)
                .map(|(_, l)| *l)
                .fold(0.0, f32::max)
        })
        .unwrap_or(0.0)
}

#[cfg(not(mobile))]
#[inline(always)]
pub fn set_analog(_: &[(i32, f32)]) {}

#[cfg(not(mobile))]
#[inline(always)]
pub fn analog(_: i32) -> f32 {
    0.0
}

#[cfg(not(mobile))]
#[inline(always)]
pub fn demand(_: &RobotDefinition, _: Option<&arena_core::mechanism::Rig>, _: Option<Entity>) {}

pub fn signature(robot: &RobotDefinition) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h = (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
        }
    };
    for c in &robot.controllers {
        eat(c.name.as_bytes());
        eat(&c.kind.to_le_bytes());
        for p in c.position {
            eat(&p.to_le_bytes());
        }
        for key in &c.keys {
            for k in key {
                eat(&k.to_le_bytes());
            }
        }
    }
    eat(&robot.heading.to_bits().to_le_bytes());
    // Rewiring a motor can reverse travel without changing any key.
    for binding in &robot.bindings {
        eat(&binding.component.to_le_bytes());
        eat(&binding.key.to_le_bytes());
        for position in binding.controller {
            eat(&position.to_le_bytes());
        }
        eat(binding.action.as_bytes());
    }
    h
}

/// One widget per keyboard-bound key, ordered by position in the wiring grid.
pub fn specs(robot: &RobotDefinition) -> Vec<Spec> {
    let mut order: Vec<_> = robot.controllers.iter().enumerate().collect();
    order.sort_by_key(|(_, c)| (c.position[1], c.position[0]));
    let mut out = Vec::new();
    for (group, c) in order {
        let name = c.name.strip_prefix("Name: ").unwrap_or(&c.name).to_string();
        for (index, native) in c.keys.iter().enumerate() {
            // Joystick slots read their pad directly and have no key a widget could press.
            let Some(BotInput::Key(code)) = BotInput::parse(native) else {
                continue;
            };
            let Some(key) = super::keys::key_for(code) else {
                continue;
            };
            let role = match (c.kind, index) {
                (1, 0) => Role::Plus,
                (1, _) => Role::Minus,
                (2, _) => Role::Switch,
                _ => Role::Button,
            };
            out.push(Spec {
                id: format!("{}-{}:{index}", c.position[0], c.position[1]),
                group: group as u32,
                role,
                name: name.clone(),
                key: super::keys::caption(key),
                code,
            });
        }
    }
    out
}

#[derive(Resource, Default)]
pub struct Surface {
    visible: bool,
    edit: bool,
    robot: String,
    hash: u64,
    specs: Vec<Spec>,
    layout: Layout,
    tracker: Tracker,
    editor: Editor,
    hold: HoldZone,
    zone_finger: Option<u64>,
    dir: Option<PathBuf>,
    window: [f32; 2],
    unseen: f32,
    revision: u64,
    pressed_keys: BTreeSet<KeyCode>,
    widget_fingers: Vec<(u64, String)>,
    pub stick: super::drive::StickState,
    menu_finger: Option<u64>,
    menu_tap: bool,
    window_entity: Option<Entity>,
}

const ZONE: f32 = 84.0;
const MENU: f32 = 48.0;

impl Surface {
    pub fn visible(&self) -> bool {
        self.visible
    }
    pub fn editing(&self) -> bool {
        self.edit
    }
    pub fn window(&self) -> [f32; 2] {
        self.window
    }

    /// Both the hint and the touch zone measure from the left on iPad, the right on Android.
    pub fn drive_edge_x(&self, x: f32) -> f32 {
        if cfg!(target_os = "android") {
            self.window[0] - x
        } else {
            x
        }
    }

    pub fn set_window_entity(&mut self, e: Entity) {
        self.window_entity = Some(e);
    }
    pub fn window_entity(&self) -> Option<Entity> {
        self.window_entity
    }
    /// True once per tap on the menu button.
    pub fn take_menu_tap(&mut self) -> bool {
        std::mem::take(&mut self.menu_tap)
    }

    /// Small always-visible button that opens the pause menu (same as Escape / Back).
    fn menu(&self) -> Px {
        Px {
            cx: self.window[0] - ZONE - 8.0 - 8.0 - MENU / 2.0,
            cy: ZONE / 2.0 + 8.0,
            w: MENU,
            h: MENU,
        }
    }

    pub fn set_window(&mut self, size: [f32; 2]) {
        if self.window != size {
            self.window = size;
            self.revision += 1;
        }
    }

    fn zone(&self) -> Px {
        Px {
            cx: self.window[0] - ZONE / 2.0 - 8.0,
            cy: ZONE / 2.0 + 8.0,
            w: ZONE,
            h: ZONE,
        }
    }

    fn rects(&self) -> Vec<(usize, Px)> {
        self.layout
            .items
            .iter()
            .enumerate()
            .map(|(i, p)| (i, Px::from_rect(p.rect, self.window)))
            .collect()
    }

    pub fn begin(&mut self, finger: u64, p: [f32; 2]) -> Owner {
        if !self.visible {
            return Owner::Mouse;
        }
        if self.zone().contains(p) && self.zone_finger.is_none() {
            self.zone_finger = Some(finger);
            return Owner::Zone;
        }
        if !self.edit && self.menu().contains(p) && self.menu_finger.is_none() {
            self.menu_finger = Some(finger);
            self.revision += 1;
            return Owner::Menu;
        }
        if self.edit {
            let window = self.window;
            self.editor.begin(finger, p, &self.layout, window);
            return Owner::Edit;
        }
        let rects = self.rects();
        let list: Vec<Px> = rects.iter().map(|(_, r)| *r).collect();
        if let Some(i) = resolve(p, &list) {
            let id = self.layout.items[i].id.clone();
            self.tracker.down(finger, id.clone());
            self.widget_fingers.push((finger, id));
            return Owner::Widget;
        }
        if self.stick.map.is_some()
            && self.stick.active.is_none()
            && self.drive_edge_x(p[0]) < self.window[0] * 0.55
        {
            let radius = super::drive::StickState::radius(self.window);
            self.stick.active = Some((finger, arena_input::Stick::new(p, radius)));
            return Owner::Stick;
        }
        Owner::Mouse
    }

    pub fn stick_move(&mut self, finger: u64, p: [f32; 2]) {
        if let Some((f, stick)) = &mut self.stick.active
            && *f == finger
        {
            stick.move_to(p);
        }
    }

    pub fn drag(&mut self, finger: u64, p: [f32; 2]) {
        let window = self.window;
        self.editor.drag(finger, p, &mut self.layout, window);
        self.revision += 1;
    }

    pub fn end(&mut self, finger: u64, owner: Owner) {
        match owner {
            Owner::Widget => {
                self.tracker.up(finger);
                self.widget_fingers.retain(|(f, _)| *f != finger);
            }
            Owner::Edit => {
                if self.editor.end(finger) {
                    self.save();
                }
            }
            Owner::Zone => {
                if self.zone_finger == Some(finger) {
                    self.zone_finger = None;
                    // A plain tap on DONE leaves arranging at once; entering needs the hold.
                    if self.edit && self.hold.progress() < 1.0 {
                        self.edit = false;
                        self.tracker.clear();
                        self.widget_fingers.clear();
                        self.save();
                        self.revision += 1;
                    }
                }
            }
            Owner::Menu => {
                if self.menu_finger == Some(finger) {
                    self.menu_finger = None;
                    self.menu_tap = true;
                    self.revision += 1;
                }
            }
            Owner::Stick => {
                if self
                    .stick
                    .active
                    .as_ref()
                    .is_some_and(|(f, _)| *f == finger)
                {
                    self.stick.active = None;
                }
            }
            Owner::Mouse => (),
        }
    }

    /// Advances the edit-mode hold zone.
    pub fn tick(&mut self, dt: f32) {
        if !self.visible {
            return;
        }
        let before = (self.hold.progress() * 20.0) as i32;
        if self.hold.update(self.zone_finger.is_some(), dt) {
            self.edit = !self.edit;
            self.tracker.clear();
            self.widget_fingers.clear();
            if !self.edit {
                self.save();
            }
            self.revision += 1;
        } else if before != (self.hold.progress() * 20.0) as i32 {
            self.revision += 1;
        }
    }

    /// A key stays down until both the widget and the physical key are released.
    pub fn key_changes(
        &mut self,
        hardware: impl IntoIterator<Item = KeyCode>,
    ) -> Vec<(KeyCode, bool)> {
        let reverse = match &self.stick.map {
            Some(map) if self.visible && !self.edit => map.reversed_arrows,
            _ => default(),
        };
        let hardware = hardware.into_iter().map(|key| match key {
            KeyCode::ArrowUp if reverse.drive => KeyCode::ArrowDown,
            KeyCode::ArrowDown if reverse.drive => KeyCode::ArrowUp,
            KeyCode::ArrowLeft if reverse.turn => KeyCode::ArrowRight,
            KeyCode::ArrowRight if reverse.turn => KeyCode::ArrowLeft,
            _ => key,
        });
        let wanted: BTreeSet<KeyCode> = self
            .specs
            .iter()
            .filter(|s| self.tracker.pressed(&s.id))
            .filter_map(|s| super::keys::key_for(s.code))
            .chain(hardware)
            .collect();
        let mut changes: Vec<_> = self
            .pressed_keys
            .difference(&wanted)
            .map(|c| (*c, false))
            .collect();
        changes.extend(wanted.difference(&self.pressed_keys).map(|c| (*c, true)));
        self.pressed_keys = wanted;
        changes
    }

    fn save(&self) {
        if let Some(dir) = &self.dir
            && let Err(e) = store::save(dir, &self.robot, &self.layout)
        {
            warn!("Cannot save the touch layout: {e}");
        }
    }
}

/// Client-local storage next to the settings file, apart from the game data.
pub fn configure(mut surface: ResMut<Surface>, options: Res<crate::Options>) {
    surface.dir = options
        .settings_file
        .parent()
        .map(|p| p.join("touch-layouts"));
}

/// Shows or hides the surface from the simulation's demand and (re)loads layouts.
pub fn sync(mut surface: ResMut<Surface>, time: Res<Time<Real>>) {
    let seen = DEMAND
        .lock()
        .map(|mut d| std::mem::replace(&mut d.seen, false))
        .unwrap_or(false);
    if seen {
        surface.unseen = 0.0;
        let (hash, name, specs, drive, body) = {
            let d = DEMAND.lock().unwrap();
            (
                d.hash,
                d.name.clone(),
                d.specs.clone(),
                d.drive.clone(),
                d.body,
            )
        };
        if !surface.visible
            || surface.hash != hash
            || surface.robot != name
            || surface.stick.body != body
        {
            let aspect = (surface.window[0] / surface.window[1].max(1.0)).max(1.0);
            let mut layout = surface
                .dir
                .as_deref()
                .and_then(|dir| store::load(dir, &name))
                .unwrap_or_default();
            layout.reconcile(&specs, aspect);
            surface.layout = layout;
            surface.hash = hash;
            surface.robot = name;
            surface.specs = specs;
            surface.stick.map = drive;
            surface.stick.body = body;
            surface.stick.release();
            surface.visible = true;
            surface.revision += 1;
        }
    } else if surface.visible {
        surface.unseen += time.delta_secs();
        if surface.unseen > 0.3 {
            // The robot is no longer driven: release everything and hide.
            surface.tracker.clear();
            surface.widget_fingers.clear();
            surface.zone_finger = None;
            surface.stick.release();
            surface.stick.map = None;
            if surface.edit {
                surface.save();
            }
            surface.edit = false;
            surface.visible = false;
            surface.revision += 1;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing. The widget tree is built once per structural change (which controls exist, edit
// mode on/off). Moving, resizing, the hold ring and press highlights only update components
// in place, so dragging never spawns entities or creates new glyph atlases per frame.
// ---------------------------------------------------------------------------------------------

#[derive(Component)]
pub struct Overlay;

#[derive(Component)]
pub struct WidgetUi {
    id: String,
    rest: Color,
    held: Color,
    line: Color,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Button,
    SwitchPill,
    SwitchDot,
    Sign,
    Name,
    Key,
    Handle,
}

#[derive(Component)]
pub struct PartOf {
    id: String,
    part: Part,
}

#[derive(Component)]
pub struct ZoneUi;

#[derive(Component)]
pub struct ZoneText;

#[derive(Component)]
pub struct MenuUi;

fn tint(group: u32, saturation: f32, lightness: f32, alpha: f32) -> Color {
    Color::hsla(
        (group as f32 * 47.0 + 200.0) % 360.0,
        saturation,
        lightness,
        alpha,
    )
}

/// Text sizes snap to a few pixel steps: every distinct size owns a glyph atlas.
fn snap(size: f32, floor: f32) -> f32 {
    ((size / 3.0).round() * 3.0).max(floor)
}

fn font_for(part: Part, min: f32) -> f32 {
    match part {
        Part::Sign => snap(min * 0.3, 9.0),
        Part::Name => snap(min * 0.15, 9.0),
        Part::Key => snap(min * 0.13, 9.0),
        _ => 0.0,
    }
}

fn box_for(part: Part, min: f32) -> (f32, f32, f32) {
    // (width, height, corner radius)
    match part {
        Part::Button => (min * 0.22, min * 0.22, min * 0.11),
        Part::SwitchPill => (min * 0.36, min * 0.18, min * 0.09),
        Part::SwitchDot => (min * 0.11, min * 0.11, min * 0.055),
        Part::Handle => (arena_input::edit::HANDLE, arena_input::edit::HANDLE, 6.0),
        _ => (0.0, 0.0, 0.0),
    }
}

fn base_alpha(role: Role) -> f32 {
    match role {
        Role::Plus => 0.24,
        Role::Minus => 0.12,
        _ => 0.18,
    }
}

/// Hash of everything that changes the entity tree (not positions or sizes).
fn structure(surface: &Surface) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h = (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
        }
    };
    eat(&[surface.visible as u8, surface.edit as u8]);
    for s in &surface.specs {
        eat(s.id.as_bytes());
        eat(s.name.as_bytes());
        eat(s.key.as_bytes());
        eat(&[s.role as u8]);
        eat(&s.group.to_le_bytes());
    }
    h
}

pub fn draw(
    mut commands: Commands,
    surface: Res<Surface>,
    overlay: Query<Entity, With<Overlay>>,
    mut widgets: Query<(&WidgetUi, &mut Node, &mut BackgroundColor, &mut BorderColor)>,
    mut parts: Query<(&PartOf, &mut Node), Without<WidgetUi>>,
    mut fonts: Query<(&PartOf, &mut TextFont), Without<WidgetUi>>,
    mut zone: Query<
        (&mut Node, &mut BackgroundColor, &mut BorderColor),
        (With<ZoneUi>, Without<WidgetUi>, Without<PartOf>),
    >,
    mut zone_text: Query<&mut Text, With<ZoneText>>,
    mut menu: Query<
        (&mut Node, &mut BackgroundColor, &mut BorderColor),
        (
            With<MenuUi>,
            Without<ZoneUi>,
            Without<WidgetUi>,
            Without<PartOf>,
        ),
    >,
    mut built: Local<u64>,
    mut applied: Local<u64>,
    mut pressed_state: Local<Vec<String>>,
) {
    let shape = structure(&surface);
    if *built != shape {
        *built = shape;
        *applied = u64::MAX;
        for e in &overlay {
            commands.entity(e).despawn();
        }
        if surface.visible {
            spawn_overlay(&mut commands, &surface);
        }
        return;
    }
    if !surface.visible {
        return;
    }
    // Press highlight: touch only the widgets whose state changed.
    let now: Vec<String> = surface.tracker.widgets().cloned().collect();
    let pressed_changed = *pressed_state != now;
    if *applied != surface.revision || pressed_changed {
        *applied = surface.revision;
        for (w, mut node, mut bg, mut border) in &mut widgets {
            let Some(rect) = surface.layout.rect(&w.id) else {
                continue;
            };
            let r = Px::from_rect(rect, surface.window);
            set_node(&mut node, &r);
            let pressed = now.contains(&w.id);
            let want_bg = if pressed { w.held } else { w.rest };
            if bg.0 != want_bg {
                bg.0 = want_bg;
            }
            let want_border = BorderColor::all(border_color(&w.line, pressed, surface.edit));
            if *border != want_border {
                *border = want_border;
            }
        }
        for (p, mut node) in &mut parts {
            let Some(rect) = surface.layout.rect(&p.id) else {
                continue;
            };
            let r = Px::from_rect(rect, surface.window);
            let min = r.w.min(r.h);
            let (w, h, radius) = box_for(p.part, min);
            if w > 0.0 {
                set_size(&mut node, w, h, radius);
            }
        }
        for (p, mut font) in &mut fonts {
            let Some(rect) = surface.layout.rect(&p.id) else {
                continue;
            };
            let r = Px::from_rect(rect, surface.window);
            let size = font_for(p.part, r.w.min(r.h));
            if size > 0.0 && font.font_size != FontSize::Px(size) {
                font.font_size = FontSize::Px(size);
            }
        }
        let z = surface.zone();
        let progress = surface.hold.progress();
        for (mut node, mut bg, mut border) in &mut zone {
            set_node(&mut node, &z);
            let want = Color::srgba(1.0, 1.0, 1.0, 0.04 + 0.4 * progress);
            if bg.0 != want {
                bg.0 = want;
            }
            *border = BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.2 + 0.5 * progress));
        }
        let held = surface.menu_finger.is_some();
        let m = surface.menu();
        for (mut node, mut bg, mut border) in &mut menu {
            set_node(&mut node, &m);
            bg.0 = Color::srgba(0.1, 0.11, 0.13, if held { 0.85 } else { 0.5 });
            *border = BorderColor::all(Color::srgba(
                0.85,
                0.88,
                0.92,
                if held { 1.0 } else { 0.55 },
            ));
        }
        for mut text in &mut zone_text {
            let want = if surface.edit { "DONE" } else { "HOLD" };
            if text.0 != want {
                text.0 = want.into();
            }
        }
        *pressed_state = now;
    }
}

fn border_color(base: &Color, pressed: bool, edit: bool) -> Color {
    // Idle: a faint outline that stays out of the picture. Edit: clearly framed blocks.
    let alpha = if pressed {
        1.0
    } else if edit {
        0.95
    } else {
        0.34
    };
    base.with_alpha(alpha)
}

fn set_size(node: &mut Node, w: f32, h: f32, radius: f32) {
    let (w, h, r) = (Val::Px(w), Val::Px(h), BorderRadius::all(Val::Px(radius)));
    if node.width != w {
        node.width = w;
    }
    if node.height != h {
        node.height = h;
    }
    if node.border_radius != r {
        node.border_radius = r;
    }
}

fn set_node(node: &mut Node, r: &Px) {
    let min = r.w.min(r.h);
    let (left, top) = (Val::Px(r.cx - r.w / 2.0), Val::Px(r.cy - r.h / 2.0));
    if node.left != left {
        node.left = left;
    }
    if node.top != top {
        node.top = top;
    }
    set_size(node, r.w, r.h, min / 2.0);
    let border = UiRect::all(Val::Px((min * 0.03).max(1.5)));
    if node.border != border {
        node.border = border;
    }
}

fn spawn_overlay(commands: &mut Commands, surface: &Surface) {
    let root = commands
        .spawn((
            Overlay,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            // Arranging dims the game so the blocks stand out.
            BackgroundColor(Color::srgba(
                0.0,
                0.0,
                0.0,
                if surface.edit { 0.5 } else { 0.0 },
            )),
            GlobalZIndex(1000),
        ))
        .id();
    for spec in &surface.specs {
        let Some(rect) = surface.layout.rect(&spec.id) else {
            continue;
        };
        let r = Px::from_rect(rect, surface.window);
        let widget = spawn_widget(commands, spec, r, surface.edit);
        commands.entity(root).add_child(widget);
    }
    let zone = surface.zone();
    let zone_node = commands
        .spawn((
            ZoneUi,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(zone.cx - zone.w / 2.0),
                top: Val::Px(zone.cy - zone.h / 2.0),
                width: Val::Px(zone.w),
                height: Val::Px(zone.h),
                border: UiRect::all(Val::Px(2.0)),
                border_radius: BorderRadius::all(Val::Px(zone.w / 2.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.04)),
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.2)),
        ))
        .with_children(|p| {
            p.spawn((
                ZoneText,
                Text::new(if surface.edit { "DONE" } else { "HOLD" }),
                TextFont {
                    font_size: FontSize::Px(12.0),
                    ..default()
                },
                TextColor(Color::srgba(1.0, 1.0, 1.0, 0.5)),
            ));
        })
        .id();
    commands.entity(root).add_child(zone_node);
    if !surface.edit {
        let m = surface.menu();
        let bar = |p: &mut ChildSpawnerCommands| {
            p.spawn((
                Node {
                    width: Val::Px(m.w * 0.42),
                    height: Val::Px(3.0),
                    border_radius: BorderRadius::all(Val::Px(1.5)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.92, 0.94, 0.97, 0.85)),
            ));
        };
        let menu_node = commands
            .spawn((
                MenuUi,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(m.cx - m.w / 2.0),
                    top: Val::Px(m.cy - m.h / 2.0),
                    width: Val::Px(m.w),
                    height: Val::Px(m.h),
                    border: UiRect::all(Val::Px(2.0)),
                    border_radius: BorderRadius::all(Val::Px(m.w / 2.0)),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    row_gap: Val::Px(4.0),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.1, 0.11, 0.13, 0.5)),
                BorderColor::all(Color::srgba(0.85, 0.88, 0.92, 0.55)),
            ))
            .with_children(|p| {
                bar(p);
                bar(p);
                bar(p);
            })
            .id();
        commands.entity(root).add_child(menu_node);
    }
}

fn spawn_widget(commands: &mut Commands, spec: &Spec, r: Px, edit: bool) -> Entity {
    let min = r.w.min(r.h);
    let id = &spec.id;
    let line = tint(spec.group, 0.6, 0.74, 1.0);
    let (rest, held) = if edit {
        (
            tint(spec.group, 0.55, 0.55, base_alpha(spec.role) + 0.14),
            tint(spec.group, 0.6, 0.7, 0.6),
        )
    } else {
        (line.with_alpha(0.05), line.with_alpha(0.4))
    };
    let (soft, faint) = if edit {
        (
            tint(spec.group, 0.45, 0.9, 0.95),
            tint(spec.group, 0.35, 0.9, 0.7),
        )
    } else {
        (line.with_alpha(0.5), line.with_alpha(0.0))
    };
    let name: String = spec.name.chars().take(9).collect();
    let part = |p: Part| PartOf {
        id: id.clone(),
        part: p,
    };
    let text_font = |p: Part| TextFont {
        font_size: FontSize::Px(font_for(p, min)),
        ..default()
    };
    commands
        .spawn((
            WidgetUi {
                id: id.clone(),
                rest,
                held,
                line,
            },
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(r.cx - r.w / 2.0),
                top: Val::Px(r.cy - r.h / 2.0),
                width: Val::Px(r.w),
                height: Val::Px(r.h),
                border: UiRect::all(Val::Px((min * 0.03).max(1.5))),
                border_radius: BorderRadius::all(Val::Px(min / 2.0)),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                row_gap: Val::Px(2.0),
                ..default()
            },
            BackgroundColor(rest),
            BorderColor::all(border_color(&line, false, edit)),
        ))
        .with_children(|p| {
            // Header icon: its shape tells the control type.
            match spec.role {
                Role::Plus | Role::Minus => {
                    p.spawn((
                        part(Part::Sign),
                        Text::new(if spec.role == Role::Plus { "+" } else { "-" }),
                        text_font(Part::Sign),
                        TextColor(soft),
                    ));
                }
                Role::Switch => {
                    let (w, h, rad) = box_for(Part::SwitchPill, min);
                    let (dw, dh, drad) = box_for(Part::SwitchDot, min);
                    p.spawn((
                        part(Part::SwitchPill),
                        Node {
                            width: Val::Px(w),
                            height: Val::Px(h),
                            border: UiRect::all(Val::Px(1.5)),
                            border_radius: BorderRadius::all(Val::Px(rad)),
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::FlexEnd,
                            padding: UiRect::all(Val::Px(2.0)),
                            ..default()
                        },
                        BorderColor::all(soft),
                    ))
                    .with_children(|s| {
                        s.spawn((
                            part(Part::SwitchDot),
                            Node {
                                width: Val::Px(dw),
                                height: Val::Px(dh),
                                border_radius: BorderRadius::all(Val::Px(drad)),
                                ..default()
                            },
                            BackgroundColor(soft),
                        ));
                    });
                }
                Role::Button => {
                    let (w, h, rad) = box_for(Part::Button, min);
                    p.spawn((
                        part(Part::Button),
                        Node {
                            width: Val::Px(w),
                            height: Val::Px(h),
                            border: UiRect::all(Val::Px(1.5)),
                            border_radius: BorderRadius::all(Val::Px(rad)),
                            ..default()
                        },
                        BorderColor::all(soft),
                    ));
                }
            }
            // Labels only while arranging; during play the shape and the faint outline suffice.
            if edit {
                p.spawn((
                    part(Part::Name),
                    Text::new(name),
                    text_font(Part::Name),
                    TextColor(soft),
                ));
                p.spawn((
                    part(Part::Key),
                    Text::new(spec.key.clone()),
                    text_font(Part::Key),
                    TextColor(faint),
                ));
            }
            if edit {
                let (w, h, rad) = box_for(Part::Handle, min);
                p.spawn((
                    part(Part::Handle),
                    Node {
                        position_type: PositionType::Absolute,
                        right: Val::Px(-w / 2.0),
                        bottom: Val::Px(-h / 2.0),
                        width: Val::Px(w),
                        height: Val::Px(h),
                        border_radius: BorderRadius::all(Val::Px(rad)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.6)),
                ));
            }
        })
        .id()
}

#[cfg(all(test, not(target_os = "android")))]
#[test]
#[ignore = "requires native robot and garage assets"]
fn left_thumb_drives_while_right_thumb_fires() {
    use crate::garage::{Garage, tests::native_garage};
    let (mut app, robot) = native_garage("Teams/Team0/Bot0.bot");
    app.update();
    let garage = app.world().resource::<Garage>();
    let map = super::DriveMap::new(&robot, garage.rig.as_ref().unwrap()).unwrap();
    let driven = map.codes();
    let actions: Vec<_> = specs(&robot)
        .into_iter()
        .filter(|s| !driven.contains(&s.code))
        .collect();
    let mut surface = Surface {
        visible: true,
        window: [1376., 1032.],
        layout: Layout::auto(&actions, 1376. / 1032.),
        specs: actions,
        ..default()
    };
    surface.stick.map = Some(map);
    assert_eq!(surface.begin(1, [270., 650.]), Owner::Stick);
    assert_eq!(surface.begin(2, [1260., 855.]), Owner::Widget);
    surface.stick_move(1, [270., 530.]);
    assert_eq!(surface.key_changes([]), [(KeyCode::Space, true)]);
    assert!(surface.key_changes([KeyCode::Space]).is_empty());
    surface.end(2, Owner::Widget);
    assert!(surface.key_changes([KeyCode::Space]).is_empty());
    assert_eq!(surface.key_changes([]), [(KeyCode::Space, false)]);
    assert_eq!(surface.stick.active.unwrap().1.deflection(), [0., -1.]);
    surface.end(1, Owner::Stick);
    assert_eq!(surface.begin(3, [1090., 650.]), Owner::Mouse);
}

#[cfg(all(test, not(target_os = "android")))]
#[test]
#[ignore = "requires RA2_COMMUNITY_BOT with reversed forward/back arrow bindings"]
fn hardware_arrows_follow_drive_direction() {
    use crate::garage::{Garage, tests::native_garage};
    let path = std::env::var("RA2_COMMUNITY_BOT").expect("path to reversed-arrow robot");
    let (mut app, robot) = native_garage(&path);
    app.update();
    let garage = app.world().resource::<Garage>();
    let map = super::DriveMap::new(&robot, garage.rig.as_ref().unwrap()).unwrap();
    let mut rewired = robot.clone();
    for binding in &mut rewired.bindings {
        binding.action = match binding.action.as_str() {
            "Spin Clockwise" => "Spin Counter-clockwise".into(),
            "Spin Counter-clockwise" => "Spin Clockwise".into(),
            _ => continue,
        };
    }
    assert_ne!(signature(&robot), signature(&rewired));
    let updated = super::DriveMap::new(&rewired, garage.rig.as_ref().unwrap()).unwrap();
    assert_eq!(updated.reversed_arrows, default());
    let mut surface = Surface {
        visible: true,
        ..default()
    };
    surface.stick.map = Some(map);
    use KeyCode::*;
    assert_eq!(surface.key_changes([ArrowUp]), [(ArrowDown, true)]);
    assert_eq!(
        surface.key_changes([ArrowDown]),
        [(ArrowDown, false), (ArrowUp, true)]
    );
    assert_eq!(surface.key_changes([]), [(ArrowUp, false)]);
    assert_eq!(surface.key_changes([ArrowLeft]), [(ArrowRight, true)]);
    assert_eq!(
        surface.key_changes([ArrowRight]),
        [(ArrowRight, false), (ArrowLeft, true)]
    );
    assert_eq!(surface.key_changes([]), [(ArrowLeft, false)]);
    for key in [Space, KeyM] {
        assert_eq!(surface.key_changes([key]), [(key, true)]);
        assert_eq!(surface.key_changes([]), [(key, false)]);
    }
    drop(app);
    for (key, sign) in [(ArrowUp, 1.), (ArrowDown, -1.)] {
        // Measure each direction from rest so momentum cannot mask reversal.
        let (mut app, robot) = native_garage(&path);
        for _ in 0..240 {
            app.update();
        }
        let body = app.world().resource::<Garage>().bodies[0];
        let start = *app.world().get::<Transform>(body).unwrap();
        let mut keys = ButtonInput::default();
        for (code, down) in surface.key_changes([key]) {
            assert!(down);
            keys.press(code);
        }
        let samples = crate::editor::controls::samples(&robot, &keys, None, true);
        for _ in 0..120 {
            {
                let mut garage = app.world_mut().resource_mut::<Garage>();
                garage.commands = garage.controls.evaluate(&robot, &samples);
            }
            app.update();
        }
        let delta = app.world().get::<Transform>(body).unwrap().translation - start.translation;
        let distance =
            delta.dot(start.rotation * Quat::from_rotation_y(robot.front()) * Vec3::NEG_Z);
        println!("{key:?} forward displacement {distance:.2} m");
        assert!(distance * sign > 0.2);
        surface.key_changes([]);
    }
    surface.stick.map = None;
    assert_eq!(surface.key_changes([ArrowUp]), [(ArrowUp, true)]);
}
