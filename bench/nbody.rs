use std::ops::{Add, AddAssign, Mul, Sub};

const STEPS: i64 = 1_000_000;
const STEP: f64 = 0.01;
const SUN_MASS: f64 = 39.47841760435743;
const DAYS: f64 = 365.24;
const ZERO: Vec3 = Vec3 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};

#[derive(Clone, Copy)]
struct Vec3 {
    x: f64,
    y: f64,
    z: f64,
}

impl Add for Vec3 {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        Self {
            x: self.x + other.x,
            y: self.y + other.y,
            z: self.z + other.z,
        }
    }
}

impl AddAssign for Vec3 {
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

impl Sub for Vec3 {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        Self {
            x: self.x - other.x,
            y: self.y - other.y,
            z: self.z - other.z,
        }
    }
}

impl Mul<f64> for Vec3 {
    type Output = Self;
    fn mul(self, k: f64) -> Self {
        Self {
            x: self.x * k,
            y: self.y * k,
            z: self.z * k,
        }
    }
}

impl Vec3 {
    fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }
}

#[derive(Clone, Copy)]
struct Body {
    place: Vec3,
    speed: Vec3,
    mass: f64,
}

impl Body {
    fn push(&mut self, force: Vec3) {
        self.speed += force;
    }

    fn advance(&mut self, time: f64) {
        self.place += self.speed * time;
    }

    fn energy(&self) -> f64 {
        self.mass * self.speed.dot(self.speed) / 2.0
    }
}

/// Newton's method, the same as in the program in Dzyga.
fn root(value: f64) -> f64 {
    let mut guess = if value > 1.0 { value } else { 1.0 };
    let mut better = (guess + value / guess) / 2.0;
    while better < guess {
        guess = better;
        better = (guess + value / guess) / 2.0;
    }
    guess
}

fn pull(a: Body, b: Body, time: f64) -> Vec3 {
    let gap = a.place - b.place;
    let square = gap.dot(gap);
    gap * (time / (square * root(square)))
}

fn pair_energy(a: Body, b: Body) -> f64 {
    let gap = a.place - b.place;
    a.mass * b.mass / root(gap.dot(gap))
}

struct System {
    sun: Body,
    jupiter: Body,
    saturn: Body,
    uranus: Body,
    neptune: Body,
}

impl System {
    fn advance(&mut self, time: f64) {
        let force = pull(self.sun, self.jupiter, time);
        self.sun.push(force * -self.jupiter.mass);
        self.jupiter.push(force * self.sun.mass);
        let force = pull(self.sun, self.saturn, time);
        self.sun.push(force * -self.saturn.mass);
        self.saturn.push(force * self.sun.mass);
        let force = pull(self.sun, self.uranus, time);
        self.sun.push(force * -self.uranus.mass);
        self.uranus.push(force * self.sun.mass);
        let force = pull(self.sun, self.neptune, time);
        self.sun.push(force * -self.neptune.mass);
        self.neptune.push(force * self.sun.mass);
        let force = pull(self.jupiter, self.saturn, time);
        self.jupiter.push(force * -self.saturn.mass);
        self.saturn.push(force * self.jupiter.mass);
        let force = pull(self.jupiter, self.uranus, time);
        self.jupiter.push(force * -self.uranus.mass);
        self.uranus.push(force * self.jupiter.mass);
        let force = pull(self.jupiter, self.neptune, time);
        self.jupiter.push(force * -self.neptune.mass);
        self.neptune.push(force * self.jupiter.mass);
        let force = pull(self.saturn, self.uranus, time);
        self.saturn.push(force * -self.uranus.mass);
        self.uranus.push(force * self.saturn.mass);
        let force = pull(self.saturn, self.neptune, time);
        self.saturn.push(force * -self.neptune.mass);
        self.neptune.push(force * self.saturn.mass);
        let force = pull(self.uranus, self.neptune, time);
        self.uranus.push(force * -self.neptune.mass);
        self.neptune.push(force * self.uranus.mass);
        self.sun.advance(time);
        self.jupiter.advance(time);
        self.saturn.advance(time);
        self.uranus.advance(time);
        self.neptune.advance(time);
    }

    fn energy(&self) -> f64 {
        let Self {
            sun,
            jupiter,
            saturn,
            uranus,
            neptune,
        } = *self;
        let mut own =
            sun.energy() + jupiter.energy() + saturn.energy() + uranus.energy() + neptune.energy();
        own -= pair_energy(sun, jupiter) + pair_energy(sun, saturn) + pair_energy(sun, uranus);
        own -= pair_energy(sun, neptune) + pair_energy(jupiter, saturn);
        own -= pair_energy(jupiter, uranus) + pair_energy(jupiter, neptune);
        own -= pair_energy(saturn, uranus) + pair_energy(saturn, neptune);
        own - pair_energy(uranus, neptune)
    }

    /// The whole system stays in one place.
    fn stop(&mut self) {
        let mut total = self.sun.speed * self.sun.mass
            + self.jupiter.speed * self.jupiter.mass
            + self.saturn.speed * self.saturn.mass;
        total += self.uranus.speed * self.uranus.mass + self.neptune.speed * self.neptune.mass;
        self.sun.push(total * (-1.0 / SUN_MASS));
    }
}

/// `speed` is in AU per day here, `mass` is a part of the mass of the Sun.
fn planet(place: Vec3, speed: Vec3, mass: f64) -> Body {
    Body {
        place,
        speed: speed * DAYS,
        mass: mass * SUN_MASS,
    }
}

fn vec(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3 { x, y, z }
}

fn main() {
    let mut system = System {
        sun: Body {
            place: ZERO,
            speed: ZERO,
            mass: SUN_MASS,
        },
        jupiter: planet(
            vec(
                4.84143144246472090,
                -1.16032004402742839,
                -0.103622044471123109,
            ),
            vec(
                0.00166007664274403694,
                0.00769901118419740425,
                -0.0000690460016972063023,
            ),
            0.000954791938424326609,
        ),
        saturn: planet(
            vec(
                8.34336671824457987,
                4.12479856412430479,
                -0.403523417114321381,
            ),
            vec(
                -0.00276742510726862411,
                0.00499852801234917238,
                0.0000230417297573763929,
            ),
            0.000285885980666130812,
        ),
        uranus: planet(
            vec(
                12.8943695621391310,
                -15.1111514016986312,
                -0.223307578892655734,
            ),
            vec(
                0.00296460137564761618,
                0.00237847173959480950,
                -0.0000296589568540237556,
            ),
            0.0000436624404335156298,
        ),
        neptune: planet(
            vec(
                15.3796971148509165,
                -25.9193146099879641,
                0.179258772950371181,
            ),
            vec(
                0.00268067772490389322,
                0.00162824170038242295,
                -0.0000951592254519715870,
            ),
            0.0000515138902046611451,
        ),
    };
    system.stop();
    println!("{:?}", system.energy());
    for _ in 0..STEPS {
        system.advance(STEP);
    }
    println!("{:?}", system.energy());
}
