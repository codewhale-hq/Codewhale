//! Points in three dimensions, and the turns the whale and its shapes make.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Point {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) z: f32,
}

impl Point {
    pub(crate) const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    /// Nod: the top comes forward.
    pub(crate) fn tilt(self, a: f32) -> Self {
        let (s, c) = a.sin_cos();
        Self {
            y: self.y * c - self.z * s,
            z: self.y * s + self.z * c,
            ..self
        }
    }

    /// Turn round: the left comes forward.
    pub(crate) fn yaw(self, a: f32) -> Self {
        let (s, c) = a.sin_cos();
        Self {
            x: self.x * c + self.z * s,
            z: self.z * c - self.x * s,
            ..self
        }
    }

    /// Turn on the page, clockwise.
    pub(crate) fn roll(self, a: f32) -> Self {
        let (s, c) = a.sin_cos();
        Self {
            x: self.x * c - self.y * s,
            y: self.x * s + self.y * c,
            ..self
        }
    }

    pub(crate) fn times(self, k: f32) -> Self {
        Self::new(self.x * k, self.y * k, self.z * k)
    }

    pub(crate) fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    pub(crate) fn unit(self) -> Self {
        let length = self.dot(self).sqrt();
        if length > 0.0 {
            self.times(1.0 / length)
        } else {
            self
        }
    }

    pub(crate) fn cross(self, o: Self) -> Self {
        Self::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }
}

pub(crate) fn fract(x: f32) -> f32 {
    x - x.floor()
}

pub(crate) fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The same scatter every time: a fixed jumble, not a random one.
pub(crate) fn hash(n: f32) -> f32 {
    let x = (f64::from(n) * 12.9898 + 4.1).sin() * 43_758.545_3;
    (x - x.floor()) as f32
}
