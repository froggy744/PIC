//! A value on its way to a target that may change at any moment: the speed
//! carries over, so quick steps make one movement.

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Spring {
    pub(crate) value: f64,
    speed: f64,
}

impl Spring {
    pub(crate) fn at(value: f64) -> Self {
        Self { value, speed: 0.0 }
    }

    /// `seconds` later (a critically damped spring, exact for any step).
    /// `follow` is how fast it goes, per second: at 20, most of the way in a
    /// fifth of a second. True once it has arrived.
    pub(crate) fn step(&mut self, target: f64, seconds: f64, follow: f64) -> bool {
        let away = self.value - target;
        let push = self.speed + follow * away;
        let decay = (-follow * seconds).exp();
        self.value = target + (away + push * seconds) * decay;
        self.speed = (self.speed - follow * push * seconds) * decay;
        let arrived = (self.value - target).abs() < 0.25 && self.speed.abs() < 10.0;
        if arrived {
            *self = Self::at(target);
        }
        arrived
    }
}
