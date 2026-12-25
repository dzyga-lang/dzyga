# The Sun and four big planets pull each other. Units: AU, years, mass of the Sun is 4 * PI * PI.

STEPS = 1_000_000
STEP = 0.01
SUN_MASS = 39.47841760435743
DAYS = 365.24

class Vec
  attr_reader :x, :y, :z
  def initialize(x:, y:, z:)
    @x = x
    @y = y
    @z = z
  end

  def +(other)
    Vec.new(x: x + other.x, y: y + other.y, z: z + other.z)
  end

  def -(other)
    Vec.new(x: x - other.x, y: y - other.y, z: z - other.z)
  end

  def *(k)
    Vec.new(x: x * k, y: y * k, z: z * k)
  end

  def dot(other)
    x * other.x + y * other.y + z * other.z
  end
end

class Body
  attr_reader :place, :speed, :mass
  def initialize(place:, speed:, mass:)
    @place = place
    @speed = speed
    @mass = mass
  end

  def push(force)
    @speed += force
  end

  def move(time)
    @place += speed * time
  end

  def energy
    mass * speed.dot(speed) / 2
  end
end

# There is no square root in the language yet, so this is Newton's method.
def root(value)
  guess = value > 1 ? value : 1.0
  better = (guess + value / guess) / 2
  while better < guess
    guess = better
    better = (guess + value / guess) / 2
  end
  guess
end

# How `a` and `b` pull each other. Multiply by the mass of the other one to get the push.
def pull(a, b, time)
  gap = a.place - b.place
  square = gap.dot(gap)
  gap * (time / (square * root(square)))
end

def pair_energy(a, b)
  gap = a.place - b.place
  a.mass * b.mass / root(gap.dot(gap))
end

class System
  attr_reader :sun, :jupiter, :saturn, :uranus, :neptune
  def initialize(sun:, jupiter:, saturn:, uranus:, neptune:)
    @sun = sun
    @jupiter = jupiter
    @saturn = saturn
    @uranus = uranus
    @neptune = neptune
  end

  def advance(time)
    force = pull(sun, jupiter, time)
    sun.push(force * -jupiter.mass)
    jupiter.push(force * sun.mass)
    force = pull(sun, saturn, time)
    sun.push(force * -saturn.mass)
    saturn.push(force * sun.mass)
    force = pull(sun, uranus, time)
    sun.push(force * -uranus.mass)
    uranus.push(force * sun.mass)
    force = pull(sun, neptune, time)
    sun.push(force * -neptune.mass)
    neptune.push(force * sun.mass)
    force = pull(jupiter, saturn, time)
    jupiter.push(force * -saturn.mass)
    saturn.push(force * jupiter.mass)
    force = pull(jupiter, uranus, time)
    jupiter.push(force * -uranus.mass)
    uranus.push(force * jupiter.mass)
    force = pull(jupiter, neptune, time)
    jupiter.push(force * -neptune.mass)
    neptune.push(force * jupiter.mass)
    force = pull(saturn, uranus, time)
    saturn.push(force * -uranus.mass)
    uranus.push(force * saturn.mass)
    force = pull(saturn, neptune, time)
    saturn.push(force * -neptune.mass)
    neptune.push(force * saturn.mass)
    force = pull(uranus, neptune, time)
    uranus.push(force * -neptune.mass)
    neptune.push(force * uranus.mass)
    sun.move(time)
    jupiter.move(time)
    saturn.move(time)
    uranus.move(time)
    neptune.move(time)
  end

  def energy
    own = sun.energy + jupiter.energy + saturn.energy + uranus.energy + neptune.energy
    own -= pair_energy(sun, jupiter) + pair_energy(sun, saturn) + pair_energy(sun, uranus)
    own -= pair_energy(sun, neptune) + pair_energy(jupiter, saturn)
    own -= pair_energy(jupiter, uranus) + pair_energy(jupiter, neptune)
    own -= pair_energy(saturn, uranus) + pair_energy(saturn, neptune)
    own - pair_energy(uranus, neptune)
  end

  # The whole system stays in one place.
  def stop
    total = sun.speed * sun.mass + jupiter.speed * jupiter.mass + saturn.speed * saturn.mass
    total += uranus.speed * uranus.mass + neptune.speed * neptune.mass
    sun.push(total * (-1 / SUN_MASS))
  end
end

# `speed` is in AU per day here, `mass` is a part of the mass of the Sun.
def planet(place, speed, mass)
  Body.new(place:, speed: speed * DAYS, mass: mass * SUN_MASS)
end

ZERO = Vec.new(x: 0.0, y: 0.0, z: 0.0)

system = System.new(
  sun: Body.new(place: ZERO, speed: ZERO, mass: SUN_MASS),
  jupiter: planet(
    Vec.new(x: 4.84143144246472090, y: -1.16032004402742839, z: -0.103622044471123109),
    Vec.new(x: 0.00166007664274403694, y: 0.00769901118419740425, z: -0.0000690460016972063023),
    0.000954791938424326609
  ),
  saturn: planet(
    Vec.new(x: 8.34336671824457987, y: 4.12479856412430479, z: -0.403523417114321381),
    Vec.new(x: -0.00276742510726862411, y: 0.00499852801234917238, z: 0.0000230417297573763929),
    0.000285885980666130812
  ),
  uranus: planet(
    Vec.new(x: 12.8943695621391310, y: -15.1111514016986312, z: -0.223307578892655734),
    Vec.new(x: 0.00296460137564761618, y: 0.00237847173959480950, z: -0.0000296589568540237556),
    0.0000436624404335156298
  ),
  neptune: planet(
    Vec.new(x: 15.3796971148509165, y: -25.9193146099879641, z: 0.179258772950371181),
    Vec.new(x: 0.00268067772490389322, y: 0.00162824170038242295, z: -0.0000951592254519715870),
    0.0000515138902046611451
  )
)
system.stop
puts system.energy
for _ in 1..STEPS
  system.advance(STEP)
end
puts system.energy
