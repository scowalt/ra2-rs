//! Shared articulated robot runtime used by the workshop and Exhibition.
pub(crate) mod camera;
pub(crate) mod damage;
pub(crate) mod device_effects;
#[cfg(test)]
mod device_tests;
pub(crate) mod devices;
pub(crate) mod drive;
#[cfg(test)]
mod internal_tests;
pub(crate) mod mass;
pub(crate) mod numbers;
#[cfg(test)]
mod ram_tests;
pub(crate) mod smart_zones;
pub(crate) mod spawn;
pub(crate) mod surface;
pub(crate) mod tyres;
use arena_core::mechanism::Command;
use arena_core::{mechanism::*, repair::Wear, robot::RobotDefinition};
use bevy::prelude::*;
use bevy_rapier3d::prelude::*;
#[derive(Component)]
pub(crate) struct RobotBody;
#[derive(Component, Clone, Copy, Debug)]
pub(crate) struct RobotOwner(pub u32);
pub(crate) struct RobotInstance {
    pub id: u32,
    pub tuning: crate::config::GarageConfig,
    pub context: Entity,
    pub rig: Option<Rig>,
    pub document: Option<RobotDefinition>,
    pub bodies: Vec<Entity>,
    pub controls: Controls,
    /// From the player, the network or the computer driver.
    pub commands: Vec<Command>,
    /// From occupied SmartZones; rebuilt every fixed step.
    pub automatic: Vec<Command>,
    pub states: Vec<ActuatorState>,
    /// Signed motor push in newtons before grip and wheel polarity, in `rig.joints` order.
    pub wheel_thrust: Vec<f32>,
    pub drive: tyres::Drive,
    /// In the order of `rig.devices`.
    pub devices: Vec<devices::Device>,
    pub zones: Vec<smart_zones::Zone>,
    pub active: bool,
    pub running: bool,
    pub damage: damage::State,
    /// Damage from earlier matches; the robot spawns with it.
    pub wear: Wear,
    /// Ground frame in the scene; spawning offsets the assembly bounds above it.
    pub placement: Option<Transform>,
    pub start_heading_override: Option<f32>,
    /// The assembly's own frame in the scene, set by spawning.
    pub origin: Mat4,
    /// Yaw of the side that the camera follows, set by spawning.
    pub front: f32,
    pub group: Group,
    pub layer: usize,
    /// Component images of a robot that belongs to another player.
    pub textures: arena_runtime::content::TextureOverrides,
}
impl RobotInstance {
    pub fn new(id: u32, context: Entity, tuning: crate::config::GarageConfig) -> Self {
        Self {
            id,
            context,
            tuning,
            rig: None,
            document: None,
            bodies: vec![],
            controls: Controls::default(),
            commands: vec![],
            automatic: vec![],
            states: vec![],
            wheel_thrust: vec![],
            drive: default(),
            devices: vec![],
            zones: vec![],
            active: false,
            running: false,
            damage: damage::State::default(),
            wear: Wear::default(),
            placement: None,
            start_heading_override: None,
            origin: Mat4::IDENTITY,
            front: 0.,
            group: Group::GROUP_2,
            layer: 9,
            textures: default(),
        }
    }
    /// Everything this robot has suffered, including what it spawned with.
    pub fn worn(&self) -> Wear {
        let shell = self.damage.shell.as_ref();
        Wear::new(
            &self.damage.health,
            shell.map(surface::Shell::dents).unwrap_or_default(),
        )
    }
    pub fn clear(&mut self, commands: &mut Commands) {
        for e in self.damage.fragments.drain(..).chain(self.bodies.drain(..)) {
            commands.entity(e).despawn();
        }
        self.rig = None;
        self.document = None;
        self.active = false;
        self.running = false;
        self.devices.clear();
        self.zones.clear();
        self.automatic.clear();
        self.wheel_thrust.clear();
        self.drive = default();
    }
    /// Every spawned robot has bodies until it is taken out.
    pub fn in_arena(&self) -> bool {
        !self.bodies.is_empty()
    }
    /// Takes the robot out of a running match: its bodies, joints, visuals and loose pieces,
    /// and the parts that act through them. The name, health and reserves stay for the HUD.
    pub fn withdraw(&mut self, commands: &mut Commands) {
        for e in self.damage.fragments.drain(..).chain(self.bodies.drain(..)) {
            commands.entity(e).despawn();
        }
        self.damage.bodies.clear();
        self.damage.shell = None;
        self.wheel_thrust.clear();
        self.drive = default();
        self.devices.clear();
        self.zones.clear();
        self.active = false;
        self.running = false;
    }
    /// What a component is told to do, by its driver and by SmartZones together.
    pub fn command(&self, component: usize) -> Command {
        let of = |list: &[Command]| list.get(component).copied().unwrap_or_default();
        of(&self.commands).merge(of(&self.automatic))
    }
    /// A working control board in a living chassis.
    pub fn controllable(&self) -> bool {
        self.damage.health.operational(0)
            && self.rig.as_ref().is_some_and(|r| r.control_board)
            && self.document.as_ref().is_some_and(|robot| {
                robot
                    .components
                    .iter()
                    .enumerate()
                    .any(|(i, c)| c.class == "ControlBoard" && self.damage.health.operational(i))
            })
    }
}
/// Composition adapter; math and robot state do not depend on a workshop page.
pub(crate) fn instances_mut<'a>(
    garage: &'a mut crate::garage::Garage,
    battle: Option<&'a mut crate::battle::Session>,
) -> impl Iterator<Item = &'a mut RobotInstance> {
    std::iter::once(&mut garage.instance)
        .chain(battle.into_iter().flat_map(|s| s.robots.iter_mut()))
}
pub(crate) fn instances<'a>(
    garage: &'a crate::garage::Garage,
    battle: Option<&'a crate::battle::Session>,
) -> impl Iterator<Item = &'a RobotInstance> {
    std::iter::once(&garage.instance).chain(battle.into_iter().flat_map(|s| s.robots.iter()))
}
pub(crate) struct GameplayPlugin;
impl Plugin for GameplayPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Time::<Fixed>::from_seconds(crate::STEP))
            .insert_resource(TimestepMode::Fixed {
                dt: crate::STEP as f32,
                substeps: 1,
            })
            .add_plugins(RapierPhysicsPlugin::<NoUserData>::default().in_fixed_schedule())
            .add_systems(
                FixedUpdate,
                (
                    smart_zones::update.after(crate::multiplayer::world::controls),
                    drive::motors,
                    devices::fire,
                    damage::capture,
                    tyres::contacts,
                    devices::forces,
                )
                    .chain()
                    .before(PhysicsSet::SyncBackend),
            )
            .add_systems(
                Update,
                (device_effects::present, device_effects::animate)
                    .chain()
                    .after(crate::battle::Presentation),
            )
            .add_systems(FixedUpdate, damage::contacts.after(PhysicsSet::Writeback))
            .add_systems(
                Update,
                numbers::project
                    .after(crate::legacy_ui::Paint)
                    .run_if(resource_exists::<crate::legacy_ui::Output>),
            );
    }
}
