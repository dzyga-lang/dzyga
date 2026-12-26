//! A more precise result of an heir's method.

use super::*;

#[test]
fn object() {
    let source = r##"class Animal
  name : String = "pet"
  def copy : Animal
    Animal.new(name: name)
  end
  def twice : Animal
    copy.copy
  end
end
class Dog < Animal
  def copy : Dog
    Dog.new(name: name)
  end
  def bark : String
    "woof"
  end
end
pet : Animal = Dog.new
puts pet.copy
puts Dog.new.copy.bark
puts Dog.new.twice
puts Animal.new.twice"##;
    let output = "Dog(name: \"pet\")\nwoof\nDog(name: \"pet\")\nAnimal(name: \"pet\")\n";
    assert_eq!(same_with_gc("result_object", source), output);
}

/// `Kennel` gives values where `Home` gives `T?`, `Empty` gives `nil`.
const HOMES: &str = r##"class Animal
  name : String = "pet"
end
class Dog < Animal
end
class Home
  def size : Int?
    nil
  end
  def pet : Animal?
    nil
  end
  def label : String?
    nil
  end
  def pair : (Animal, Int?)
    (Animal.new, nil)
  end
end
class Kennel < Home
  def size : Int
    3
  end
  def pet : Dog
    Dog.new(name: "Rex")
  end
  def label : String
    "k"
  end
  def pair : (Dog, Int)
    (Dog.new, 5)
  end
end
class Empty < Home
  def size : nil
    nil
  end
  def pet : nil
    nil
  end
  def label : nil
    nil
  end
  def pair : (Animal, nil)
    (Animal.new(name: "e"), nil)
  end
end
def show(home : Home)
  puts home.size
  puts home.size == nil
  puts home.pet
  puts home.pet == nil
  puts home.label
  puts home.size ?? 7
  animal, count = home.pair
  puts animal
  puts count
end
"##;
const HOME: &str = "\ntrue\n\ntrue\n\n7\nAnimal(name: \"pet\")\n\n";
const KENNEL: &str = "3\nfalse\nDog(name: \"Rex\")\nfalse\nk\n3\nDog(name: \"pet\")\n5\n";
const EMPTY: &str = "\ntrue\n\ntrue\n\n7\nAnimal(name: \"e\")\n\n";

#[test]
fn value_instead_of_nil() {
    let source = format!(
        "{HOMES}show(Home.new)\nshow(Kennel.new)\nshow(Empty.new)\nputs Kennel.new.size + 1"
    );
    let output = format!("{HOME}{KENNEL}{EMPTY}4\n");
    assert_eq!(same_with_gc("result_nil", &source), output);
}

#[test]
fn one_heir_is_created() {
    for (name, output) in [("Kennel", KENNEL), ("Empty", EMPTY)] {
        let source = format!("{HOMES}show({name}.new)");
        let name = format!("result_one_{name}");
        assert_eq!(same_with_gc(&name, &source), output);
    }
}

/// Results of all kinds: structs, nested tuples, arrays, fields, operators and `def self.`.
const KINDS: &str = r##"struct Size
  w : Int = 1
  name : String = "s"
end
class Animal
  name : String = "pet"
end
class Dog < Animal
  age : Int = 3
end
class Vec
  x : Int = 1
  def +(other : Vec) : Vec?
    nil
  end
  def [](i : Int) : Int?
    nil
  end
end
class Vec3 < Vec
  def +(other : Vec) : Vec3
    Vec3.new(x: x + other.x)
  end
  def [](i : Int) : Int
    x + i
  end
end
class Home
  size : Int? = nil
  lazy pet : Animal? = nil
  count : Int = 0
  invariant count >= 0
  def area : Size?
    nil
  end
  def deep : ((Animal, String?), Int?)?
    nil
  end
  def list : Array(Int)?
    nil
  end
  def given(n : Int = 4) : Int?
    nil
  end
  def itself : Home?
    nil
  end
  def self.make : Home?
    nil
  end
end
class Kennel < Home
  dog : Dog = Dog.new(name: "Ace")
  def size : Int
    42
  end
  def pet : Dog
    dog
  end
  def area : Size
    Size.new(w: 9, name: "big #{count}")
  end
  def deep : ((Dog, String), Int)
    ((dog, "x#{count}"), 8)
  end
  def list : Array(Int)
    [1, 2, count]
  end
  def given(n : Int = 5) : Int
    n * 2
  end
  def itself : Kennel
    self
  end
  def self.make : Kennel
    new
  end
end
def show(home : Home)
  puts home.size, home.pet, home.area, home.deep, home.list, home.given, home.given(7), home.itself == nil
  puts home.size == nil, home.area == nil, home.deep == nil, home.list == nil
  area = home.area
  if area
    puts area.w + 1
  end
  list = home.list ?? [0]
  list << 5
  puts list
end
"##;

#[test]
fn tuple_and_other_kinds() {
    let main = r##"show(Kennel.new(count: 6))
puts Home.make == nil, Kennel.make.dog.age, Kennel.new.itself.dog
a : Vec = Vec3.new(x: 5)
b = Vec.new
puts a + b, b + a, a[2], b[2]
puts (Vec3.new + b).x"##;
    let all = format!("{KINDS}show(Home.new)\n{main}");
    let output = same_with_gc("result_kinds", &all);
    let deep = "((Dog(name: \"Ace\", age: 3), \"x6\"), 8)\n";
    assert!(output.contains(deep), "{output}");
    // No `Home` is created.
    let one = same_with_gc("result_kinds_one", &format!("{KINDS}{main}"));
    assert!(output.ends_with(&one), "{output}");
}

#[test]
fn super_and_requires() {
    let source = r##"class Home
  def size : Int?
    nil
  end
  def pair : (Int?, String?)?
    nil
  end
end
class Next < Home
  def size : Int
    requires true
    3
  end
  def pair : (Int, String)
    (1, "a")
  end
end
class Last < Next
  def size : Int
    super + 1
  end
end
def show(home : Home) : Int
  x = home.size
  puts home.pair
  x ?? 0
end
puts show(Last.new)
homes : Array(Home) = [Next.new, Last.new]
i = 0
while i < homes.size
  puts homes[i].size, homes[i].pair
  i += 1
end"##;
    let output = "(1, \"a\")\n4\n3\n(1, \"a\")\n4\n(1, \"a\")\n";
    assert_eq!(same_with_gc("result_super", source), output);
}

#[test]
fn around() {
    let source = r##"decorator shown
  around do |call|
    puts call.name
    call.run
  end
end
class Animal
  @shown
  def copy : Animal
    Animal.new
  end
end
class Dog < Animal
  @shown
  def copy : Dog
    super
    Dog.new
  end
  def bark : String
    "woof"
  end
end
pet : Animal = Dog.new
puts pet.copy, Dog.new.copy.bark"##;
    let output = "copy\ncopy\ncopy\ncopy\nDog()\nwoof\n";
    assert_eq!(same_with_gc("result_around", source), output);
}

#[test]
fn code_of_the_parent() {
    let source = r##"class Animal
  def bark : String
    "none"
  end
end
class Dog < Animal
  def bark : String
    "woof"
  end
end
class Cat < Animal
end
class Home
  def size : Int?
    nil
  end
  def pet : Animal?
    nil
  end
  def double : Int
    (size ?? 1) * 2
  end
  def look
    puts self.size == nil, size, self.pet == nil
    found = pet
    puts found.bark if found
    a, b = pair
    puts a, b == nil, b ?? 0
    n = size
    n = nil
    puts n
  end
  def pair : (Animal, Int?)
    (Animal.new, nil)
  end
end
class Kennel < Home
  def size : Int
    3
  end
  def pet : Dog
    Dog.new
  end
  def pair : (Dog, Int)
    (Dog.new, 5)
  end
end
puts Kennel.new.double, Home.new.double
Kennel.new.look
Home.new.look"##;
    let output =
        "6\n2\nfalse\n3\nfalse\nwoof\nDog()\nfalse\n5\n\ntrue\n\ntrue\nAnimal()\ntrue\n0\n\n";
    assert_eq!(same_with_gc("result_parent", source), output);
}

#[test]
fn heir_with_its_own_parameter() {
    let source = r##"class Animal
  def bark : String
    "none"
  end
end
class Dog < Animal
  def bark : String
    "woof"
  end
end
class Cat < Animal
end
class Box(T)
  item : T
  def twin : Box(T)
    self
  end
  def first : T?
    item
  end
end
class Pair(U) < Box(U)
  other : U
  def twin : Pair(U)
    self
  end
  def first : U
    other
  end
end
p = Pair(Int).new(item: 1, other: 2)
b : Box(Int) = p
puts p.twin.other + p.first, b.twin.item, b.first, b.first == nil
puts Pair(Dog).new(item: Dog.new, other: Dog.new).first.bark"##;
    assert_eq!(
        same_with_gc("result_generic", source),
        "4\n1\n2\nfalse\nwoof\n"
    );
}

#[test]
fn second_names_and_a_struct_of_one_value() {
    let source = r##"type Rows = Array(Int)
struct Id(Int)
class Animal
end
class Dog < Animal
end
type Pet = Animal?
type Pup = Dog
type Two(T) = (T, Int?)
class Home
  def rows : Rows?
    nil
  end
  def pet : Pet
    nil
  end
  def id : Id?
    nil
  end
  def two : Two(Animal)
    (Animal.new, nil)
  end
end
class Next < Home
  def rows : Array(Int)
    [1]
  end
  def pet : Pup
    Dog.new
  end
  def id : Id
    Id.new(5)
  end
  def two : Two(Dog)
    (Dog.new, 4)
  end
end
home : Home = Next.new
puts home.rows, home.pet, home.id, home.id == nil, home.two, Next.new.id.value"##;
    let output = "[1]\nDog()\n5\nfalse\n(Dog(), 4)\n5\n";
    assert_eq!(same_with_gc("result_names", source), output);
}
