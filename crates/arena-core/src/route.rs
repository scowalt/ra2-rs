//! The way a computer robot of the original takes through an arena.
//!
//! The arena script draws the arena for its robots: collision lines that they keep
//! away from, and points of view (POVs) that are linked where a robot can get from one
//! to the other. `docs/NATIVE_ROUTE_AUDIT.md` says where each rule is in the original.
//! Points are the script's x and z.
use crate::Vec2;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Pov {
    pub at: Vec2,
    pub links: Vec<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Routes {
    pub lines: Vec<[Vec2; 2]>,
    pub povs: BTreeMap<u32, Pov>,
}

#[derive(Clone, Copy, PartialEq)]
enum Node {
    Pov(u32),
    /// The start or the goal, which are no POVs.
    Loose(Vec2),
}
struct Visit {
    node: Node,
    at: Vec2,
    from: usize,
    cost: f32,
    left: f32,
}

impl Routes {
    /// Whether a robot can go straight from one point to another. The original tries a
    /// point every half radius, and not the last one.
    pub fn straight(&self, from: Vec2, to: Vec2, radius: f32) -> bool {
        !samples(from, to, radius).any(|point| self.touches(point, radius))
    }

    /// Every point from start to goal. Both are part of it, moved clear of the lines.
    /// Without a way it is the straight one, as in the original.
    pub fn path(&self, from: Vec2, to: Vec2, radius: f32) -> Vec<Vec2> {
        if self.straight(from, to, radius) {
            return vec![from, to];
        }
        let from = self.freed(from, radius);
        let to = self.freed(to, radius);
        self.search(from, to, radius)
            .unwrap_or_else(|| vec![from, to])
    }

    /// A circle touches a line where its edge crosses it. A line that lies inside the
    /// circle from end to end does not count.
    fn touches(&self, centre: Vec2, radius: f32) -> bool {
        self.lines.iter().any(|&[a, b]| {
            let along = b - a;
            let off = a - centre;
            let square = along.length_squared();
            let half = off.dot(along);
            let root = half * half - square * (off.length_squared() - radius * radius);
            root >= 0.
                && square > 0.
                && [-root.sqrt(), root.sqrt()]
                    .iter()
                    .any(|root| (0. ..=1.).contains(&((root - half) / square)))
        })
    }

    /// A point too close to a line moves towards the first POV on whose way it gets clear.
    fn freed(&self, point: Vec2, radius: f32) -> Vec2 {
        if !self.touches(point, radius) {
            return point;
        }
        self.povs
            .values()
            .find_map(|pov| samples(point, pov.at, radius).find(|&p| !self.touches(p, radius)))
            .unwrap_or(point)
    }

    /// The original's A* counts the squares of the distances, both behind and ahead.
    fn search(&self, from: Vec2, to: Vec2, radius: f32) -> Option<Vec<Vec2>> {
        let goal = Node::Loose(to);
        let mut open = vec![Visit {
            node: Node::Loose(from),
            at: from,
            from: 0,
            cost: 0.,
            left: from.distance_squared(to),
        }];
        let mut closed: Vec<Visit> = vec![];
        loop {
            let next = (0..open.len()).min_by(|&a, &b| {
                let total = |i: usize| open[i].cost + open[i].left;
                total(a).total_cmp(&total(b))
            })?;
            let here = open.swap_remove(next);
            if here.node == goal {
                let mut path = vec![here.at];
                let mut from = here.from;
                while let Some(visit) = closed.get(from) {
                    path.push(visit.at);
                    if from == 0 {
                        break;
                    }
                    from = visit.from;
                }
                path.reverse();
                return Some(path);
            }
            let index = closed.len();
            for (node, at) in self.successors(&here, to, radius) {
                let cost = here.cost + here.at.distance_squared(at);
                let known = |visit: &Visit| visit.node == node;
                if closed.iter().any(|v| known(v) && v.cost <= cost)
                    || open.iter().any(|v| known(v) && v.cost <= cost)
                {
                    continue;
                }
                open.retain(|v| !known(v));
                open.push(Visit {
                    node,
                    at,
                    from: index,
                    cost,
                    left: at.distance_squared(to),
                });
            }
            closed.push(here);
            if closed.len() > 1000 {
                return None;
            }
        }
    }

    /// The start sees POVs, a POV sees the goal, and a link needs no clear way.
    fn successors(&self, here: &Visit, to: Vec2, radius: f32) -> Vec<(Node, Vec2)> {
        let pov = |id: u32| Some((Node::Pov(id), self.povs.get(&id)?.at));
        match here.node {
            Node::Loose(at) => self
                .povs
                .iter()
                .filter(|(_, pov)| self.straight(at, pov.at, radius))
                .map(|(&id, pov)| (Node::Pov(id), pov.at))
                .collect(),
            Node::Pov(id) => self
                .straight(here.at, to, radius)
                .then_some((Node::Loose(to), to))
                .into_iter()
                .chain(self.povs[&id].links.iter().filter_map(|&id| pov(id)))
                .collect(),
        }
    }
}

fn samples(from: Vec2, to: Vec2, radius: f32) -> impl Iterator<Item = Vec2> {
    let step = radius * 0.5;
    let way = to - from;
    let count = (way.length() / step) as usize;
    let step = way.normalize_or_zero() * step;
    (0..count).map(move |i| from + step * i as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Arenas/Bridge.py` with hazards off.
    fn bridge() -> Routes {
        let line = |a: [f32; 2], b: [f32; 2]| [a.into(), b.into()];
        let pov = |x, z, links: &[u32]| Pov {
            at: Vec2::new(x, z),
            links: links.to_vec(),
        };
        Routes {
            lines: vec![
                line([-12.7, 12.7], [-12.7, -12.7]),
                line([-12.7, -12.7], [-2.5, -15.2]),
                line([-2.5, -15.2], [2.5, -15.2]),
                line([2.5, -15.2], [12.7, -12.7]),
                line([12.7, -12.7], [12.7, 12.7]),
                line([12.7, 12.7], [2.5, 15.2]),
                line([2.5, 15.2], [-2.5, 15.2]),
                line([-2.5, 15.2], [-12.7, 12.7]),
                line([-2.9, 10.6], [-2.9, -10.6]),
                line([2.9, 10.6], [2.9, -10.6]),
            ],
            povs: [
                pov(0., 13.5, &[1, 2, 3]),
                pov(0., -13., &[0, 4, 5]),
                pov(4.5, -12., &[0, 6]),
                pov(-4.5, -12., &[0, 7]),
                pov(4.5, 12., &[1, 6]),
                pov(-4.5, 12., &[1, 7]),
                pov(9.5, 0., &[2, 4]),
                pov(-9.5, 0., &[3, 5]),
            ]
            .into_iter()
            .enumerate()
            .map(|(id, pov)| (id as u32, pov))
            .collect(),
        }
    }

    #[test]
    fn a_clear_way_is_straight_and_a_line_blocks_it_a_radius_away() {
        let routes = bridge();
        let (a, b) = (Vec2::new(-8., -6.), Vec2::new(-8., 6.));
        assert_eq!(routes.path(a, b, 1.), [a, b]);
        let beside = Vec2::new(-3.8, -6.);
        assert!(!routes.straight(beside, Vec2::new(-3.8, 6.), 1.));
        assert!(routes.straight(beside, Vec2::new(-3.8, 6.), 0.8));
    }

    #[test]
    fn a_line_inside_the_circle_from_end_to_end_is_overlooked() {
        let mut routes = Routes::default();
        routes.lines.push([Vec2::new(-0.5, 0.), Vec2::new(0.5, 0.)]);
        assert!(!routes.touches(Vec2::ZERO, 1.));
        assert!(routes.touches(Vec2::new(0.8, 0.), 1.));
        assert!(!routes.touches(Vec2::new(1.6, 0.), 1.));
    }

    #[test]
    fn links_lead_through_the_pit_without_a_look_at_the_lines() {
        // POV 0 lies north of the pit and is linked to 2 and 3 at its south end, right
        // through it. POV 6 cannot be reached on another way.
        let routes = bridge();
        let (a, b) = (Vec2::new(-8., 6.4), Vec2::new(8., -6.5));
        let path = routes.path(a, b, 1.);
        let through = path
            .windows(2)
            .any(|leg| samples(leg[0], leg[1], 1.).any(|p| p.x.abs() < 2.9 && p.y.abs() < 10.6));
        assert!(through, "{path:?}");
        assert_eq!((path[0], path[path.len() - 1]), (a, b));
    }

    #[test]
    fn a_robot_at_a_wall_first_moves_clear_of_it() {
        let routes = bridge();
        let from = Vec2::new(-12.2, 6.);
        let path = routes.path(from, Vec2::new(0., 13.5), 1.);
        assert_ne!(path[0], from);
        assert!(!routes.touches(path[0], 1.), "{path:?}");
    }

    #[test]
    fn without_points_the_way_is_straight_even_when_it_is_blocked() {
        let routes = Routes {
            povs: BTreeMap::new(),
            ..bridge()
        };
        let (a, b) = (Vec2::new(-8., 0.), Vec2::new(8., 0.));
        assert!(!routes.straight(a, b, 1.));
        assert_eq!(routes.path(a, b, 1.), [a, b]);
    }
}
