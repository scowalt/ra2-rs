//! Fixed-capacity CPU particles with no ECS types, so limits and expiry are testable alone.
use super::art::Sprite;
use arena_core::effects::{Debris, Strike};
use bevy::prelude::{Quat, Transform, Vec2, Vec3};

const fn capacity(desktop: usize) -> usize {
    if cfg!(mobile) { desktop / 2 } else { desktop }
}
pub(super) const SPARKS: usize = capacity(512);
pub(super) const SHRAPNEL: usize = capacity(192);
pub(super) const SMOKE: usize = capacity(160);

#[derive(Clone, Copy)]
struct Particle {
    position: Vec3,
    velocity: Vec3,
    life: f32,
    duration: f32,
    /// Half-width in metres.
    size: f32,
    angle: f32,
    spin: f32,
    sprite: Sprite,
    floor: Option<f32>,
}

/// Each kind has its own ring, so a smoking wreck cannot evict sparks.
struct Ring {
    items: Vec<Particle>,
    cursor: usize,
    capacity: usize,
    alive: usize,
}
impl Ring {
    fn new(capacity: usize) -> Self {
        Self {
            items: Vec::with_capacity(capacity),
            cursor: 0,
            capacity,
            alive: 0,
        }
    }
    fn push(&mut self, particle: Particle) {
        if self.items.len() < self.capacity {
            self.items.push(particle);
            self.alive += 1;
        } else {
            let slot = &mut self.items[self.cursor];
            self.alive += usize::from(slot.life <= 0.);
            *slot = particle;
            self.cursor = (self.cursor + 1) % self.capacity;
        }
    }
    fn clear(&mut self) {
        self.items.clear();
        self.cursor = 0;
        self.alive = 0;
    }
    fn step(&mut self, mut update: impl FnMut(&mut Particle), dt: f32) {
        for p in self.items.iter_mut().filter(|p| p.life > 0.) {
            p.life -= dt;
            if p.life <= 0. {
                self.alive -= 1;
            } else {
                update(p);
            }
        }
        if self.alive == 0 {
            self.clear();
        }
    }
    fn live(&self) -> impl Iterator<Item = &Particle> {
        self.items.iter().filter(|p| p.life > 0.)
    }
}

fn fall(p: &mut Particle, dt: f32, gravity: f32, bounce: f32) {
    p.velocity.y -= gravity * dt;
    p.position += p.velocity * dt;
    p.angle += p.spin * dt;
    if let Some(floor) = p.floor
        && p.position.y < floor
        && p.velocity.y < 0.
    {
        p.position.y = floor;
        p.velocity.y *= -bounce;
        p.velocity.x *= 0.6;
        p.velocity.z *= 0.6;
        p.spin *= 0.5;
        // Slow pieces settle instead of jittering on the floor.
        if p.velocity.y < 0.4 {
            p.velocity = Vec3::ZERO;
            p.spin = 0.;
        }
    }
}

/// Vertex data for one mesh of independent quads.
#[derive(Default)]
pub(super) struct Quads {
    pub positions: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
}
impl Quads {
    pub fn clear(&mut self) {
        self.positions.clear();
        self.uvs.clear();
        self.colors.clear();
    }
    pub fn len(&self) -> usize {
        self.positions.len() / 4
    }
    pub fn push(&mut self, centre: Vec3, right: Vec3, up: Vec3, sprite: Sprite, color: [f32; 4]) {
        let uv = sprite.uv();
        for (x, y) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
            self.positions
                .push((centre + right * x + up * y).to_array());
            self.uvs.push([
                if x < 0. { uv.min.x } else { uv.max.x },
                if y < 0. { uv.max.y } else { uv.min.y },
            ]);
            self.colors.push(color);
        }
    }
}

pub(super) struct Particles {
    sparks: Ring,
    shrapnel: Ring,
    smoke: Ring,
    rng: u32,
}
impl Default for Particles {
    fn default() -> Self {
        Self {
            sparks: Ring::new(SPARKS),
            shrapnel: Ring::new(SHRAPNEL),
            smoke: Ring::new(SMOKE),
            rng: 0xa51f73c9,
        }
    }
}
impl Particles {
    pub fn random(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng as f32 / u32::MAX as f32
    }
    fn scatter(&mut self) -> Vec3 {
        Vec3::new(
            self.random() - 0.5,
            self.random() - 0.5,
            self.random() - 0.5,
        ) * 2.
    }
    /// Live (sparks, shrapnel, smoke).
    pub fn alive(&self) -> (usize, usize, usize) {
        (self.sparks.alive, self.shrapnel.alive, self.smoke.alive)
    }
    pub fn is_empty(&self) -> bool {
        self.alive() == (0, 0, 0)
    }
    pub fn clear(&mut self) {
        self.sparks.clear();
        self.shrapnel.clear();
        self.smoke.clear();
    }
    /// `strike` is in world space; without a floor nothing bounces.
    pub fn emit(&mut self, strike: &Strike, floor: Option<f32>) {
        let burst = strike.burst();
        let origin = strike.point + strike.outward * 0.03;
        let floor = floor.map(|y| y + 0.01);
        for _ in 0..burst.sparks {
            let direction = (strike.outward + self.scatter() * 0.9).normalize_or(strike.outward);
            let speed = (1.8 + self.random() * 3.5) * burst.speed;
            let duration = 0.25 + self.random() * 0.35;
            let size = 0.05 + self.random() * 0.04;
            self.sparks.push(Particle {
                position: origin,
                velocity: direction * speed,
                life: duration,
                duration,
                size,
                angle: 0.,
                spin: 0.,
                sprite: Sprite::Spark,
                floor,
            });
        }
        for _ in 0..burst.shrapnel {
            let direction =
                (strike.outward * 0.8 + Vec3::Y * 0.9 + self.scatter()).normalize_or(Vec3::Y);
            let speed = (1. + self.random() * 2.2) * burst.speed;
            let duration = 1. + self.random();
            let size = 0.07 + self.random() * 0.07;
            let angle = self.random() * std::f32::consts::TAU;
            let spin = (self.random() - 0.5) * 22.;
            let sprites: &[Sprite] = match strike.debris {
                Debris::Metal => &[
                    Sprite::Metal,
                    Sprite::NutBolt,
                    Sprite::MetalPlate,
                    Sprite::MetalSlice,
                ],
                Debris::Rubber => &[Sprite::Rubber, Sprite::RubberSlice],
            };
            let sprite = sprites[(self.random() * sprites.len() as f32) as usize % sprites.len()];
            self.shrapnel.push(Particle {
                position: origin,
                velocity: direction * speed,
                life: duration,
                duration,
                size,
                angle,
                spin,
                sprite,
                floor,
            });
        }
        for _ in 0..burst.smoke {
            let offset = self.scatter() * 0.12;
            self.puff(origin + offset);
        }
    }
    pub fn puff(&mut self, position: Vec3) {
        let velocity = Vec3::new(
            (self.random() - 0.5) * 0.3,
            0.4 + self.random() * 0.4,
            (self.random() - 0.5) * 0.3,
        );
        let duration = 1.2 + self.random() * 0.8;
        let size = 0.13 + self.random() * 0.09;
        self.smoke(position, velocity, duration, size);
    }
    /// The emitter of a damaged motor (0x48dc50). It sits inside the chassis, so the puffs
    /// have to rise fast to show above the lid.
    pub fn motor_smoke(&mut self, position: Vec3) {
        let velocity = Vec3::new(self.random() - 0.5, 2., self.random() - 0.5);
        let duration = 0.7 + (self.random() - 0.5) * 0.5;
        self.smoke(position, velocity, duration, 0.1);
    }
    fn smoke(&mut self, position: Vec3, velocity: Vec3, duration: f32, size: f32) {
        let angle = self.random() * std::f32::consts::TAU;
        let spin = (self.random() - 0.5) * 1.5;
        let sprite =
            [Sprite::Smoke, Sprite::Smoke2, Sprite::Smoke3][(self.random() * 3.) as usize % 3];
        self.smoke.push(Particle {
            position,
            velocity,
            life: duration,
            duration,
            size,
            angle,
            spin,
            sprite,
            floor: None,
        });
    }
    pub fn step(&mut self, dt: f32) {
        if dt <= 0. {
            return;
        }
        self.sparks.step(|p| fall(p, dt, 6., 0.45), dt);
        self.shrapnel.step(|p| fall(p, dt, 9.81, 0.35), dt);
        self.smoke.step(
            |p| {
                p.position += p.velocity * dt;
                p.angle += p.spin * dt;
            },
            dt,
        );
    }
    /// Sparks go into the additive mesh; debris and smoke into the alpha-blended one.
    pub fn write(&self, camera: &Transform, additive: &mut Quads, blended: &mut Quads) {
        let (right, up) = (camera.rotation * Vec3::X, camera.rotation * Vec3::Y);
        let facing = camera.rotation * Vec3::Z;
        let turned = |angle: f32| {
            let q = Quat::from_axis_angle(facing, angle);
            (q * right, q * up)
        };
        for p in self.sparks.live() {
            // Stretched along the motion so a short life still reads as a streak.
            let axis = p.velocity.try_normalize().unwrap_or(up);
            let side = axis
                .cross(camera.translation - p.position)
                .try_normalize()
                .unwrap_or(right);
            let length = Vec2::new(p.velocity.length() * 0.06, p.size * 2.)
                .max_element()
                .min(0.36);
            let fade = (p.life / p.duration * 2.).min(1.);
            additive.push(
                p.position,
                side * p.size,
                axis * length,
                Sprite::Spark,
                [2.2, 1.6, 0.9, fade],
            );
        }
        for p in self.smoke.live() {
            let age = 1. - p.life / p.duration;
            let size = p.size * (1. + 2.2 * age);
            // The original fades linearly, but blends in display space. In linear light the
            // same dark smoke looks paler, and this curve makes up for part of that.
            let alpha = 1. - age.powf(2.2);
            let (x, y) = turned(p.angle);
            blended.push(
                p.position,
                x * size,
                y * size,
                p.sprite,
                [1., 1., 1., alpha],
            );
        }
        for p in self.shrapnel.live() {
            let fade = (p.life / p.duration * 3.).min(1.);
            let (x, y) = turned(p.angle * 0.5);
            // Narrowing and widening reads as a piece tumbling end over end.
            let flip = p.angle.cos().abs().max(0.3);
            blended.push(
                p.position,
                x * p.size * flip,
                y * p.size,
                p.sprite,
                [1., 1., 1., fade],
            );
        }
    }
    #[cfg(test)]
    pub fn reserved(&self) -> [usize; 3] {
        [&self.sparks, &self.shrapnel, &self.smoke].map(|r| r.items.capacity())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn strike(hp: f32) -> Strike {
        Strike {
            component: 0,
            body: 0,
            point: Vec3::Y,
            outward: Vec3::Y,
            hp,
            sparks: true,
            debris: Debris::Metal,
            mark: None,
            broke: hp > 100.,
        }
    }
    #[test]
    fn each_kind_is_bounded_and_the_buffers_never_grow() {
        let mut pool = Particles::default();
        let reserved = pool.reserved();
        for _ in 0..5000 {
            pool.emit(&strike(500.), Some(0.));
            pool.puff(Vec3::ZERO);
            pool.step(0.001);
        }
        assert_eq!(pool.alive(), (SPARKS, SHRAPNEL, SMOKE));
        assert_eq!(pool.reserved(), reserved);
        let (mut additive, mut blended) = default_quads();
        pool.write(
            &Transform::from_xyz(0., 2., 4.),
            &mut additive,
            &mut blended,
        );
        assert_eq!(additive.len(), SPARKS);
        assert_eq!(blended.len(), SHRAPNEL + SMOKE);
    }
    fn default_quads() -> (Quads, Quads) {
        Default::default()
    }
    #[test]
    fn smoke_cannot_evict_sparks_and_everything_expires() {
        let mut pool = Particles::default();
        pool.emit(&strike(30.), None);
        let (sparks, ..) = pool.alive();
        for _ in 0..SMOKE * 3 {
            pool.puff(Vec3::ZERO);
        }
        assert_eq!(pool.alive(), (sparks, 0, SMOKE));
        pool.step(0.);
        assert_eq!(pool.alive(), (sparks, 0, SMOKE), "paused time ages nothing");
        for _ in 0..60 {
            pool.step(0.05);
        }
        assert!(pool.is_empty());
        let (mut additive, mut blended) = default_quads();
        pool.write(&Transform::IDENTITY, &mut additive, &mut blended);
        assert_eq!((additive.len(), blended.len()), (0, 0));
    }
    #[test]
    fn a_harder_hit_throws_more_and_debris_lands_on_the_floor() {
        let mut soft = Particles::default();
        soft.emit(&strike(2.), Some(0.));
        let mut hard = Particles::default();
        hard.emit(&strike(200.), Some(0.));
        assert!(hard.alive().0 > soft.alive().0);
        assert_eq!(soft.alive().1, 0);
        assert!(hard.alive().1 > 0 && hard.alive().2 > 0);
        for _ in 0..18 {
            hard.step(0.05);
        }
        assert!(hard.shrapnel.live().count() > 0);
        assert!(hard.shrapnel.live().all(|p| p.position.y >= 0.01 - 1e-5));
    }
}
