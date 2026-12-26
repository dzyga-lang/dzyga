//! Methods of heirs with a more precise result at run time.

mod common;

use common::check;

const PETS: &str = "class Animal
  name : String = \"pet\"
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
    \"woof\"
  end
end
";

#[track_caller]
fn pets(code: &str, expected: &str) {
    check(&format!("{PETS}{code}"), expected);
}

#[test]
fn method_of_the_object() {
    pets("puts Dog.new.copy.bark", "woof\n");
    pets(
        "pet : Animal = Dog.new\nputs pet.copy\nputs Dog.new.twice",
        "Dog(name: \"pet\")\nDog(name: \"pet\")\n",
    );
}

#[test]
fn method_of_the_class_itself() {
    check(
        "class User
  def self.guest : User
    new
  end
end
class Admin < User
  level : Int = 1
  def self.guest : Admin
    new
  end
end
puts Admin.guest.level, User.guest",
        "1\nUser()\n",
    );
}

#[test]
fn getter() {
    let classes = "class Home
  writable pet : Animal = Dog.new(name: \"Rex\")
  def seen : String
    pet.name
  end
end
class Kennel < Home
  dog : Dog = Dog.new(name: \"Ace\")
  def pet : Dog
    dog
  end
  def names : (String, String)
    (self.pet.name, pet.name)
  end
end
kennel = Kennel.new
";
    pets(
        &format!(
            "{classes}puts kennel.pet.bark, kennel.names\nkennel.pet = Animal.new(name: \"Tom\")
puts kennel.names"
        ),
        "woof\n(\"Ace\", \"Rex\")\n(\"Ace\", \"Tom\")\n",
    );
}

#[test]
fn abstract_method_and_a_field() {
    pets(
        "mixin HasPet
  abstract def pet : Animal
  def title : String
    \"owner of #{pet.name}\"
  end
end
class DogOwner
  include HasPet
  pet : Dog
end
class Shelter
  include HasPet
  def pet : Dog
    Dog.new(name: \"Ace\")
  end
end
owner = DogOwner.new(pet: Dog.new(name: \"Rex\"))
puts owner.title, owner.pet.bark, Shelter.new.title, Shelter.new.pet.bark",
        "owner of Rex\nwoof\nowner of Ace\nwoof\n",
    );
}

#[test]
fn mixins_and_super() {
    pets(
        "mixin A
  def make : Animal
    Animal.new
  end
end
mixin B
  def make : Dog
    case super
    in d : Dog then d
    in a then Dog.new(name: \"new #{a.name}\")
    end
  end
end
class Home
  include A
  include B
end
puts Home.new.make.bark, Home.new.make.name",
        "woof\nnew pet\n",
    );
}

#[test]
fn abstract_method_of_the_same_type() {
    check(
        "mixin Shape
  abstract def twin : Shape
  def pair : (Shape, Shape)
    (self, twin)
  end
end
class Square
  include Shape
  side : Int = 1
  def twin : Square
    Square.new(side: side + 1)
  end
end
puts Square.new.pair, Square.new.twin.side",
        "(Square(side: 1), Square(side: 2))\n2\n",
    );
}

#[test]
fn value_instead_of_an_optional_one() {
    pets(
        "class Home
  def size : Int?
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
  def pair : (Dog, Int)
    (Dog.new, 5)
  end
end
homes : Array(Home) = [Home.new, Kennel.new]
homes.each do |home|
  puts home.size, home.size == nil, home.size ?? 7, home.pair
end
puts Kennel.new.size + 1",
        "\ntrue\n7\n(Animal(name: \"pet\"), nil)\n3\nfalse\n3\n(Dog(name: \"pet\"), 5)\n4\n",
    );
}

#[test]
fn lambda_whose_result_nobody_needs() {
    check(
        "class Home
  def work : (() -> nil)
    ->() { nil }
  end
end
class Next < Home
  def work : (() -> Int)
    ->() { 5 }
  end
end
home : Home = Next.new
puts home.work.call, Next.new.work.call",
        "\n5\n",
    );
}

#[test]
fn mixin_does_not_see_the_type_of_its_host() {
    let output = "Cat() Cat() Cat() Cat() Cat() Cat()\n";
    check(
        "class Animal
  def copy : Animal
    Animal.new
  end
end
class Dog < Animal
  def copy : Dog
    Dog.new
  end
end
class Cat < Animal
end
mixin M
  abstract def pet : Animal
  abstract def [](i : Int) : Animal
  abstract def <<(i : Int) : Animal
  def go
    a = pet.copy
    a = Cat.new
    b = self.pet.copy
    b = Cat.new
    c = self[0].copy
    c = Cat.new
    d = self[0]
    d = Cat.new
    e = self << 1
    e = Cat.new
    f = (self << 1).copy
    f = Cat.new
    puts \"#{a} #{b} #{c} #{d} #{e} #{f}\"
  end
end
class Home
  include M
  pet : Dog = Dog.new
  def [](i : Int) : Dog
    Dog.new
  end
  def <<(i : Int) : Dog
    Dog.new
  end
end
Home.new.go",
        output,
    );
}

#[test]
fn operators_in_a_mixin() {
    check(
        "mixin M
  abstract def +(other : M) : M
  abstract def twin : M
  def go(wide : M)
    x = self + self
    x = wide
    me = self
    y = me + me
    y = wide
    z = me.twin
    z = wide
    all = [self].map { |s| s.twin }
    all << wide << x << y << z
    puts all.size
  end
end
class Home
  include M
  def +(other : M) : Home
    self
  end
  def twin : Home
    self
  end
end
class Other < Home
end
Home.new.go(Other.new)",
        "5\n",
    );
}
