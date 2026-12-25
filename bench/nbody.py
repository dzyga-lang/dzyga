# The same program as nbody.dzg.
STEPS = 1_000_000
STEP = 0.01
SUN_MASS = 39.47841760435743
DAYS = 365.24


class Vec:
    __slots__ = ("x", "y", "z")

    def __init__(self, x, y, z):
        self.x = x
        self.y = y
        self.z = z

    def __add__(self, other):
        return Vec(self.x + other.x, self.y + other.y, self.z + other.z)

    def __sub__(self, other):
        return Vec(self.x - other.x, self.y - other.y, self.z - other.z)

    def __mul__(self, k):
        return Vec(self.x * k, self.y * k, self.z * k)

    def dot(self, other):
        return self.x * other.x + self.y * other.y + self.z * other.z


class Body:
    __slots__ = ("place", "speed", "mass")

    def __init__(self, place, speed, mass):
        self.place = place
        self.speed = speed
        self.mass = mass

    def push(self, force):
        self.speed += force

    def move(self, time):
        self.place += self.speed * time

    def energy(self):
        return self.mass * self.speed.dot(self.speed) / 2


def root(value):
    guess = value if value > 1 else 1.0
    better = (guess + value / guess) / 2
    while better < guess:
        guess = better
        better = (guess + value / guess) / 2
    return guess


def pull(a, b, time):
    gap = a.place - b.place
    square = gap.dot(gap)
    return gap * (time / (square * root(square)))


def pair_energy(a, b):
    gap = a.place - b.place
    return a.mass * b.mass / root(gap.dot(gap))


class System:
    __slots__ = ("sun", "jupiter", "saturn", "uranus", "neptune")

    def __init__(self, sun, jupiter, saturn, uranus, neptune):
        self.sun = sun
        self.jupiter = jupiter
        self.saturn = saturn
        self.uranus = uranus
        self.neptune = neptune

    def advance(self, time):
        force = pull(self.sun, self.jupiter, time)
        self.sun.push(force * -self.jupiter.mass)
        self.jupiter.push(force * self.sun.mass)
        force = pull(self.sun, self.saturn, time)
        self.sun.push(force * -self.saturn.mass)
        self.saturn.push(force * self.sun.mass)
        force = pull(self.sun, self.uranus, time)
        self.sun.push(force * -self.uranus.mass)
        self.uranus.push(force * self.sun.mass)
        force = pull(self.sun, self.neptune, time)
        self.sun.push(force * -self.neptune.mass)
        self.neptune.push(force * self.sun.mass)
        force = pull(self.jupiter, self.saturn, time)
        self.jupiter.push(force * -self.saturn.mass)
        self.saturn.push(force * self.jupiter.mass)
        force = pull(self.jupiter, self.uranus, time)
        self.jupiter.push(force * -self.uranus.mass)
        self.uranus.push(force * self.jupiter.mass)
        force = pull(self.jupiter, self.neptune, time)
        self.jupiter.push(force * -self.neptune.mass)
        self.neptune.push(force * self.jupiter.mass)
        force = pull(self.saturn, self.uranus, time)
        self.saturn.push(force * -self.uranus.mass)
        self.uranus.push(force * self.saturn.mass)
        force = pull(self.saturn, self.neptune, time)
        self.saturn.push(force * -self.neptune.mass)
        self.neptune.push(force * self.saturn.mass)
        force = pull(self.uranus, self.neptune, time)
        self.uranus.push(force * -self.neptune.mass)
        self.neptune.push(force * self.uranus.mass)
        self.sun.move(time)
        self.jupiter.move(time)
        self.saturn.move(time)
        self.uranus.move(time)
        self.neptune.move(time)

    def energy(self):
        own = self.sun.energy() + self.jupiter.energy() + self.saturn.energy() + self.uranus.energy() + self.neptune.energy()
        own -= pair_energy(self.sun, self.jupiter) + pair_energy(self.sun, self.saturn) + pair_energy(self.sun, self.uranus)
        own -= pair_energy(self.sun, self.neptune) + pair_energy(self.jupiter, self.saturn)
        own -= pair_energy(self.jupiter, self.uranus) + pair_energy(self.jupiter, self.neptune)
        own -= pair_energy(self.saturn, self.uranus) + pair_energy(self.saturn, self.neptune)
        return own - pair_energy(self.uranus, self.neptune)

    def stop(self):
        total = self.sun.speed * self.sun.mass + self.jupiter.speed * self.jupiter.mass + self.saturn.speed * self.saturn.mass
        total += self.uranus.speed * self.uranus.mass + self.neptune.speed * self.neptune.mass
        self.sun.push(total * (-1 / SUN_MASS))


def planet(place, speed, mass):
    return Body(place, speed * DAYS, mass * SUN_MASS)


def main():
    zero = Vec(0.0, 0.0, 0.0)
    system = System(
      sun=Body(place=zero, speed=zero, mass=SUN_MASS),
      jupiter=planet(
        Vec(x=4.84143144246472090, y=-1.16032004402742839, z=-0.103622044471123109),
        Vec(x=0.00166007664274403694, y=0.00769901118419740425, z=-0.0000690460016972063023),
        0.000954791938424326609
      ),
      saturn=planet(
        Vec(x=8.34336671824457987, y=4.12479856412430479, z=-0.403523417114321381),
        Vec(x=-0.00276742510726862411, y=0.00499852801234917238, z=0.0000230417297573763929),
        0.000285885980666130812
      ),
      uranus=planet(
        Vec(x=12.8943695621391310, y=-15.1111514016986312, z=-0.223307578892655734),
        Vec(x=0.00296460137564761618, y=0.00237847173959480950, z=-0.0000296589568540237556),
        0.0000436624404335156298
      ),
      neptune=planet(
        Vec(x=15.3796971148509165, y=-25.9193146099879641, z=0.179258772950371181),
        Vec(x=0.00268067772490389322, y=0.00162824170038242295, z=-0.0000951592254519715870),
        0.0000515138902046611451
      )
    )
    system.stop()
    print(system.energy())
    for _ in range(STEPS):
        system.advance(STEP)
    print(system.energy())


main()
