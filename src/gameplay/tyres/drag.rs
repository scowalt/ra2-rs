use super::*;

pub(crate) type Scenery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Friction,
        &'static RigidBody,
        Has<FixedSceneryProxy>,
    ),
    Without<drive::Motor>,
>;

// The original resolves scenery contacts before hinges (52ac1d, 523c51).
// A resting spinner can lose its own momentum to the floor, not the whole
// robot's. Rapier solves both together.
pub(super) fn coasting_friction<'a>(
    entity: Entity,
    full: Friction,
    pose: &Transform,
    velocity: &Velocity,
    mass: &ReadWorldMassProperties,
    pairs: impl Iterator<Item = ContactPairView<'a>>,
    scenery: &Scenery,
) -> Friction {
    let mut normal = 0.;
    let mut stop = 0.;
    let mut floor = None;
    for pair in pairs.filter(|p| p.has_any_active_contact()) {
        let first = pair.collider1() == Some(entity);
        let other = if first {
            pair.collider2()
        } else {
            pair.collider1()
        };
        let Some((material, kind, fixed_proxy)) = other.and_then(|e| scenery.get(e).ok()) else {
            return full;
        };
        let stationary = *kind == RigidBody::Fixed || fixed_proxy;
        if !stationary
            || material.combine_rule != CoefficientCombineRule::Average
            || floor.is_some_and(|f| f != material.coefficient)
        {
            return full;
        }
        floor = Some(material.coefficient);
        for manifold in pair.solver_manifolds() {
            let n = manifold.normal();
            let up = if first { -n.y } else { n.y };
            if up < 0.4 {
                return full;
            }
            for contact in manifold.points().filter(|c| c.impulse() > 0.) {
                let (part, local) = if first {
                    (manifold.subshape_pose1(), contact.local_p1())
                } else {
                    (manifold.subshape_pose2(), contact.local_p2())
                };
                let point = pose.transform_point(part.map_or(local, |t| t.transform_point(local)));
                let slip = velocity
                    .linear_velocity_at_point(point, mass.center_of_mass)
                    .reject_from_normalized(n);
                let twist = (point - mass.center_of_mass).cross(slip.normalize_or_zero());
                let inverse =
                    mass.effective_inv_mass.x + twist.dot(mass.effective_world_inv_inertia * twist);
                if inverse <= 0. {
                    return full;
                }
                normal += contact.impulse();
                stop += contact.impulse() * (slip.length() / inverse);
            }
        }
    }
    let Some(floor) = floor.filter(|_| normal > 0.) else {
        return full;
    };
    let weighted_stop_impulse = stop / normal;
    let limit = weighted_stop_impulse / normal;
    if limit >= (full.coefficient + floor) * 0.5 {
        full
    } else if limit <= floor {
        Friction {
            coefficient: limit,
            combine_rule: CoefficientCombineRule::Min,
        }
    } else {
        Friction::coefficient(2. * limit - floor)
    }
}
