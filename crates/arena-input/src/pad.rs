/// Stick and trigger readings below this are noise from a resting pad.
pub const DEAD_ZONE: f32 = 0.15;

pub fn dead_zone(v: f32) -> f32 {
    if v.abs() < DEAD_ZONE {
        0.0
    } else {
        (v.signum() * (v.abs() - DEAD_ZONE) / (1.0 - DEAD_ZONE)).clamp(-1.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resting_stick_requests_nothing_and_full_deflection_everything() {
        assert_eq!(dead_zone(0.1), 0.0);
        assert_eq!(dead_zone(-0.1), 0.0);
        assert_eq!(dead_zone(1.0), 1.0);
        assert_eq!(dead_zone(-1.0), -1.0);
    }
}
