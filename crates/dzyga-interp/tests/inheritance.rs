//! Inheritance: fields and methods of the parent, overriding, `super`.

mod common;

use common::{check, check_panic, execute};

const PETS: &str = "class Animal
  name : String = \"?\"
  legs : Int = 4
  def voice : String
    \"...\"
  end
  def feed(times : Int = 1) : Int
    times
  end
end
";

/// `Dog < Animal` with this body and the code after it.
#[track_caller]
fn dog(body: &str, code: &str, expected: &str) {
    let source = format!("{PETS}class Dog < Animal\n{body}\nend\n{code}");
    check(&source, expected);
}

/// Classes `A` and `B < A` with these bodies and the code after them.
fn pair(a: &str, b: &str, code: &str) -> String {
    format!("class A\n{a}\nend\nclass B < A\n{b}\nend\n{code}")
}

// The parent of a class

#[test]
fn parent_below() {
    check(
        "class Dog < Animal\nend\nclass Animal\n  name : String\nend\nputs Dog.new(name: \"Rex\").name",
        "Rex\n",
    );
}

#[test]
fn long_chain_of_classes() {
    let mut source = "class C0\n  def f(n : Int) : Int\n    n + 1\n  end\nend\n".to_string();
    for i in 1..1000 {
        source += &format!(
            "class C{i} < C{}\n  def f{i} : Int\n    f({i})\n  end\nend\n",
            i - 1
        );
    }
    check(
        &format!("{source}puts C999.new.f(1), C999.new.f1, C999.new.f999"),
        "2\n2\n1000\n",
    );
}

// Creating a subclass

#[test]
fn new_takes_fields_of_the_parent() {
    let classes =
        "class Dog < Animal\n  tricks : Int = 0\nend\nclass Animal\n  name : String\nend\n";
    check(
        &format!("{classes}puts Dog.new(tricks: 3, name: \"Rex\")"),
        "Dog(name: \"Rex\", tricks: 3)\n",
    );
    check(
        &pair("  private token : String", "", "puts B.new(token: \"x\")"),
        "B()\n",
    );
}

#[test]
fn default_uses_a_field_of_the_parent() {
    check(
        &pair(
            "  width : Int",
            "  height : Int = width * 2",
            "puts B.new(width: 3).height",
        ),
        "6\n",
    );
}

// A field of the parent with another value

#[test]
fn repeated_field() {
    dog(
        "  legs : Int = 2\n  def lose\n    legs = 1\n  end",
        "puts Dog.new, Animal.new\nd = Dog.new\nd.lose\nputs d",
        "Dog(name: \"?\", legs: 2)\nAnimal(name: \"?\", legs: 4)\nDog(name: \"?\", legs: 1)\n",
    );
    check(
        &pair(
            "  name : String",
            "  name : String = \"Rex\"",
            "puts B.new.name",
        ),
        "Rex\n",
    );
    // The code of the parent sees the same field.
    check(
        &pair(
            "  legs : Int = 4\n  def show : Int\n    legs\n  end",
            "  legs : Int = 2\n  def lose\n    legs = 1\n  end",
            "b = B.new\nputs b.show\nb.lose\nputs b.show",
        ),
        "2\n1\n",
    );
}

// Fields of the parent in a subclass

#[test]
fn fields_of_the_parent() {
    dog(
        "  def show : String\n    \"dog #{name}\"\n  end",
        "puts Dog.new(name: \"Rex\").show",
        "dog Rex\n",
    );
    dog(
        "  def f\n    self.legs = 5\n    self.legs += 1\n  end
  def learn(legs : Int)\n    self.legs = legs\n  end",
        "d = Dog.new\nd.f\nputs d.legs\nd.learn(9)\nputs d.legs",
        "6\n9\n",
    );
}

/// `A` with a struct field `p` and the methods `a`, in `B` the method `f` runs `body`.
fn with_point(a: &str, body: &str, code: &str) -> String {
    let a = format!("  p : Point = Point.new\n{a}");
    let b = format!("  def f\n    {body}\n  end");
    format!(
        "struct Point\n  x : Int = 0\n  def move\n    x += 1\n  end\nend\n{}",
        pair(&a, &b, code)
    )
}

#[test]
fn write_into_a_struct_of_the_parent() {
    let code = "b = B.new\nb.f\nputs b.p.x";
    check(&with_point("", "p.x = 5", code), "5\n");
    check(&with_point("", "self.p.x = 5", code), "5\n");
    check(&with_point("", "p.move", code), "1\n");
    check(&with_point("", "[7].each { |n| p.x = n }", code), "7\n");
    // A bare name does not call the getter.
    let getter = "  def p : Point\n    Point.new(x: 9)\n  end";
    check(
        &with_point(getter, "p.x = 5\n    puts p.x", "B.new.f"),
        "5\n",
    );
}

#[test]
fn write_into_a_struct_with_a_setter() {
    let message = "ReadOnlyError: field `x` of struct `Point` cannot be changed: `self.p` has its own setter, \
                   write `self.p = self.p.with(x: ...)`";
    let setter = "  def p=(value : Point)\n    super(value)\n  end";
    let own = "  def p=(value : Point)\n    p = value\n  end";
    let heir = format!("class C < B\n{setter}\nend\nC.new.f");
    for place in ["p.x", "self.p.x"] {
        let body = format!("{place} = 5");
        check_panic(&with_point(own, &body, "B.new.f"), place, message);
        check_panic(&with_point("", &body, &heir), place, message);
        let in_b = with_point("", &format!("{body}\n  end\n{setter}\n  def g"), "B.new.f");
        check_panic(&in_b, place, message);
    }
    // Reading and calling methods that do not write is allowed.
    check(&with_point(own, "puts p.x", "B.new.f"), "0\n");
}

// `private` and a subclass

#[test]
fn private_in_the_code_of_the_parent() {
    let user = "class User
  private token : String
  def same?(other : User) : Bool
    token == other.token
  end
  def open : Int
    secret + self.secret
  end
  def ask(other : User) : Int
    other.secret
  end
  private def secret : Int
    7
  end
end
class Admin < User
end
user = User.new(token: \"x\")
admin = Admin.new(token: \"x\")
";
    check(
        &format!("{user}puts user.same?(admin), admin.same?(user), admin.open, user.ask(admin)"),
        "true\ntrue\n14\n7\n",
    );
    check_panic(
        &format!("{user}admin.secret"),
        "admin.secret",
        "NoMethodError: `secret` is a `private` method of class `User`, it cannot be called from outside",
    );
}

#[test]
fn private_of_another_object_in_an_heir() {
    let source = |code: &str| {
        pair(
            "  private token : String = \"\"\n  private def secret : Int\n    1\n  end",
            &format!("  def f(other : B)\n    {code}\n  end"),
            "b = B.new\nb.f(b)",
        )
    };
    check_panic(
        &source("puts other.token"),
        "other.token",
        "NoMethodError: `token` is a `private` field of class `A`, it is not visible from outside",
    );
    check_panic(
        &source("other.secret"),
        "other.secret",
        "NoMethodError: `secret` is a `private` method of class `A`, it cannot be called from outside",
    );
}

#[test]
fn own_variable_with_a_private_name() {
    check(
        &pair(
            "  private token : Int = 1\n  def show : Int\n    token\n  end",
            "  def f\n    token = 5\n    puts token\n  end",
            "b = B.new\nb.f\nputs b.show",
        ),
        "5\n1\n",
    );
}

// Access from outside

#[test]
fn write_to_another_object() {
    check(
        &pair(
            "  name : String = \"Anya\"",
            "  def f(other : A)\n    other.name = \"Olya\"\n  end",
            "a = A.new\nB.new.f(a)\nputs a.name",
        ),
        "Olya\n",
    );
    check_panic(
        &pair(
            "  def f(other : A)\n    other.level = 5\n  end",
            "  level : Int = 1",
            "A.new.f(B.new)",
        ),
        "other.level",
        "NoMethodError: field `level` of class `B` cannot be changed from outside: it is not `writable`",
    );
}

#[test]
fn write_into_a_struct_of_another_object() {
    let point = "struct Point\n  x : Int = 0\nend\n";
    let write = "  def f(other : A)\n    other.p.x = 5\n  end";
    let field = "  p : Point = Point.new";
    check(
        &format!(
            "{point}{}",
            pair(field, write, "a = A.new\nB.new.f(a)\nputs a.p.x")
        ),
        "5\n",
    );
    check_panic(
        &format!("{point}{}", pair(write, field, "A.new.f(B.new)")),
        "other.p.x",
        "ReadOnlyError: field `x` of struct `Point` cannot be changed: the struct is in field `p` of class `B`, \
         and the field is not `writable`",
    );
}

// Methods of the parent

#[test]
fn method_of_the_parent() {
    dog("", "puts Dog.new.voice, Dog.new.feed(3)", "...\n3\n");
}

#[test]
fn overridden_method_from_the_code_of_the_parent() {
    for call in ["voice", "self.voice", "voice()"] {
        let a = format!(
            "  name : String\n  def voice : String\n    \"...\"\n  end
  def to_s : String\n    \"#{{name}}: #{{{call}}}\"\n  end"
        );
        let b = "  def voice : String\n    \"woof\"\n  end";
        let code = "puts B.new(name: \"Rex\"), A.new(name: \"Rex\")";
        check(&pair(&a, b, code), "Rex: woof\nRex: ...\n");
    }
}

#[test]
fn overridden_method_from_a_block_and_a_lambda() {
    check(
        &pair(
            "  def voice : String\n    \"...\"\n  end
  def f\n    [1].each { |_| puts voice }\n    g = ->() { voice }\n    puts g.call\n  end",
            "  def voice : String\n    \"woof\"\n  end",
            "B.new.f",
        ),
        "woof\nwoof\n",
    );
}

#[test]
fn overridden_method_with_a_block_and_labels() {
    check(
        &pair(
            "  def run(a : Int, b : Int = 1, &block : Int -> nil)\n  end
  def f\n    run(b: 5, a: 2) { |n| puts n }\n    run(3) { |n| puts n }\n  end",
            "  def run(a : Int, b : Int = 7, &block : Int -> nil)
    try block.call(a)\n    try block.call(b)\n  end",
            "B.new.f",
        ),
        "2\n5\n3\n7\n",
    );
}

#[test]
fn getter_from_the_code_of_the_parent() {
    check(
        &pair(
            "  name : String = \"a\"\n  def f\n    puts self.name, name, self.name.strip\n  end",
            "  def name : String\n    \" getter\"\n  end",
            "B.new.f\nA.new.f",
        ),
        " getter\na\ngetter\na\na\na\n",
    );
}

#[test]
fn setter_from_the_code_of_the_parent() {
    check(
        &pair(
            "  x : Float = 0\n  def f\n    self.x = 1\n    self.x += 1\n    puts x\n  end",
            "  def x=(value : Float)\n    super(value * 10)\n  end",
            "B.new.f\nA.new.f",
        ),
        "110.0\n2.0\n",
    );
}

#[test]
fn default_of_the_chosen_method() {
    check(
        &pair(
            "  def feed(times : Int = 1) : Int\n    times\n  end
  def f : Int\n    feed\n  end",
            "  def feed(times : Int = 2) : Int\n    times\n  end",
            "puts A.new.f, B.new.f, B.new.feed",
        ),
        "1\n2\n2\n",
    );
}

#[test]
fn function_of_the_file_from_the_parent() {
    check(
        &format!(
            "def title : String\n  \"function\"\nend\n{}",
            pair(
                "  def f : String\n    title\n  end",
                "  def title : String\n    \"method\"\n  end\n  def g : String\n    title\n  end",
                "puts B.new.f, B.new.g",
            )
        ),
        "function\nmethod\n",
    );
}

#[test]
fn method_of_the_parent_and_a_function() {
    check(
        &format!(
            "def title : String\n  \"function\"\nend\n{}",
            pair(
                "  def title : String\n    \"method\"\n  end",
                "  def f : String\n    title\n  end",
                "puts B.new.f",
            )
        ),
        "method\n",
    );
}

#[test]
fn operator_of_the_parent() {
    check(
        "class Animal
  age : Int
  def <=>(other : Animal) : Int
    age <=> other.age
  end
end
class Dog < Animal
end
class Cat < Animal
end
dog = Dog.new(age: 1)
cat = Cat.new(age: 2)
puts dog < cat, cat < dog",
        "true\nfalse\n",
    );
}

#[test]
fn type_of_a_parameter_of_an_overridden_method() {
    check(
        &pair(
            "  def half(x : Float) : Float\n    x\n  end\n  def f : Float\n    half(3)\n  end",
            "  def half(x : Float) : Float\n    x / 2\n  end",
            "puts B.new.f",
        ),
        "1.5\n",
    );
}

// A getter and a setter for a field of the parent

#[test]
fn setter_to_a_field_of_the_parent() {
    check(
        &pair(
            "  writable name : String",
            "  def name=(value : String)\n    super(value.strip)\n  end",
            "b = B.new(name: \" Anya \")\nputs \"[#{b.name}]\"\nb.name = \" Olya \"
puts \"[#{b.name}]\"",
        ),
        "[Anya]\n[Olya]\n",
    );
}

#[test]
fn getter_to_a_field_of_the_parent() {
    check(
        &pair(
            "  name : String = \"Anya\"",
            "  def name : String\n    \"[#{super}]\"\n  end",
            "puts B.new.name, A.new.name",
        ),
        "[Anya]\nAnya\n",
    );
}

#[test]
fn setter_opens_a_field() {
    let source = pair(
        "  name : String = \"Anya\"",
        "  def name=(value : String)\n    super\n  end",
        "b = B.new\nb.name = \"Olya\"\nputs b.name\na = A.new\na.name = \"Olya\"",
    );
    let message = "NoMethodError: field `name` of class `A` cannot be changed from outside: it is not `writable`";
    let expected = ("Olya\n".to_string(), Some(("a.name", message.to_string())));
    assert_eq!(execute(&source), expected);
}

#[test]
fn public_getter_and_setter_of_a_private_field() {
    check(
        &pair(
            "  private name : String\n  def name : String\n    name.strip\n  end
  def name=(value : String)\n    name = value\n  end
  def show : String\n    self.name\n  end",
            "  def name : String\n    \"[#{super}]\"\n  end
  def name=(value : String)\n    super(\"#{value}!\")\n  end",
            "b = B.new(name: \" Anya \")\nputs b.name, b.show\nb.name = \"Olya\"\nputs b.name",
        ),
        "[Anya !]\n[Anya !]\n[Olya!]\n",
    );
}

// `super` without arguments

#[test]
fn super_passes_the_same_arguments() {
    let feed = "  def feed(food : String, times : Int) : String";
    let a = format!("{feed}\n    \"#{{food}} x#{{times}}\"\n  end");
    let b = format!("{feed}\n    \"woof, #{{super}}\"\n  end");
    let code = "puts B.new.feed(\"bone\", 2)";
    check(&pair(&a, &b, code), "woof, bone x2\n");
    let b = format!("{feed}\n    times = times * 2\n    super\n  end");
    let code = "puts B.new.feed(\"bone\", times: 2)";
    check(&pair(&a, &b, code), "bone x4\n");
}

#[test]
fn super_passes_the_block() {
    let each = "  def each(&block : Int -> nil)";
    check(
        &pair(
            &format!("{each}\n    [1, 2].each(&block)\n  end"),
            &format!("{each}\n    super\n    [0].each {{ |_| super }}\n  end"),
            "B.new.each { |n| puts n }",
        ),
        "1\n2\n1\n2\n",
    );
}

#[test]
fn super_finds_a_far_ancestor() {
    dog(
        "end\nclass Puppy < Dog\n  def voice : String\n    \"#{super}!\"\n  end",
        "puts Puppy.new.voice",
        "...!\n",
    );
}

#[test]
fn super_and_a_loop_variable() {
    check(
        &pair(
            "  def f(n : Int)\n    puts n\n  end",
            "  def f(n : Int)
    for n in 1..2\n      super\n      g = ->() { super\n        puts n }\n      g.call\n    end
  end",
            "B.new.f(10)",
        ),
        "10\n10\n1\n10\n10\n2\n",
    );
}

#[test]
fn super_passes_unnamed_parameters() {
    let f = "  def f(_ : Int, _ : Int)";
    check(
        &pair(
            &format!("{f}\n    puts \"A\"\n  end\n  def g(_ : Int, b : Int) : Int\n    b\n  end"),
            &format!(
                "{f}\n    super\n    h = ->() {{ super }}\n    h.call\n  end
  def g(_ : Int, b : Int) : Int\n    h = ->() {{ super }}\n    h.call\n  end"
            ),
            "B.new.f(1, 2)\nputs B.new.g(1, 2)",
        ),
        "A\nA\n2\n",
    );
}

#[test]
fn two_supers() {
    let voice = "  def voice : String";
    check(
        &pair(
            &format!("{voice}\n    \"woof\"\n  end"),
            &format!("{voice}\n    \"#{{super}}-#{{super}}\"\n  end"),
            "puts B.new.voice",
        ),
        "woof-woof\n",
    );
}

/// `super` from `B` on an object of `C` calls `A`, not `B` again.
#[test]
fn super_does_not_depend_on_the_object() {
    let voice = |code: &str| format!("  def voice : String\n    {code}\n  end");
    let source = format!(
        "class A\n{}\nend\nclass B < A\n{}\nend\nclass C < B\n{}\nend\nputs C.new.voice",
        voice("\"a\""),
        voice("\"b#{super}\""),
        voice("\"c#{super}\"")
    );
    check(&source, "cba\n");
}

// `super` with arguments

#[test]
fn super_with_other_arguments() {
    let rename = "  def rename(name : String)";
    check(
        &pair(
            &format!("{rename}\n    puts \"[#{{name}}]\"\n  end"),
            &format!("{rename}\n    super(name.strip)\n    super name\n  end"),
            "B.new.rename(\" Anya \")",
        ),
        "[Anya]\n[ Anya ]\n",
    );
}

#[test]
fn super_takes_defaults_of_the_parent() {
    dog(
        "  def feed(times : Int = 2) : Int\n    super() * 10 + times\n  end",
        "puts Dog.new.feed",
        "12\n",
    );
}

#[test]
fn super_with_a_block() {
    let each = "  def each(from : Int, &block : Int -> nil)";
    let a = format!("{each}\n    try block.call(from)\n  end");
    let code = "B.new.each(1) { |n| puts n }";
    let b = format!("{each}\n    super(from + 1, &block)\n  end");
    check(&pair(&a, &b, code), "2\n");
    let b = format!("{each}\n    try super(5) {{ |n| try block.call(n * 2) }}\n  end");
    check(&pair(&a, &b, code), "10\n");
}

#[test]
fn super_with_its_own_block() {
    let each = "  def each(&block : Int -> nil)";
    check(
        &pair(
            &format!("{each}\n    [1, 2].each(&block)\n  end"),
            &format!("{each}\n    try super() {{ |n| try block.call(n * 2) }}\n  end"),
            "B.new.each { |n| puts n }",
        ),
        "2\n4\n",
    );
}

// Where `super` can be written

#[test]
fn super_in_a_block() {
    check(
        &pair(
            "  total : Int = 0\n  def add(n : Int)\n    total += n\n  end",
            "  def add(n : Int)\n    [1, 2].each { |_| super }\n  end",
            "b = B.new\nb.add(5)\nputs b.total",
        ),
        "10\n",
    );
}

#[test]
fn super_in_a_lambda() {
    let later = "  def later(n : Int) : (() -> Int)";
    let a = format!("{later}\n    ->() {{ n }}\n  end");
    for call in ["super(n)", "super"] {
        let b = format!("{later}\n    ->() {{ {call}.call }}\n  end");
        check(&pair(&a, &b, "puts B.new.later(5).call"), "5\n");
    }
    // The lambda sees the new value of the parameter, and `super` in it does too.
    let b = format!("{later}\n    f = ->() {{ super.call }}\n    n = 7\n    f\n  end");
    check(&pair(&a, &b, "puts B.new.later(5).call"), "7\n");
}

#[test]
fn super_in_an_operator() {
    check(
        &pair(
            "  tricks : Array(String) = []\n  def <<(trick : String)\n    tricks << trick\n  end",
            "  def <<(trick : String)\n    super(trick.strip)\n  end",
            "b = B.new\nb << \" sit \"\nputs b.tricks",
        ),
        "[\"sit\"]\n",
    );
}

// `super` when the parent has no method of its own

#[test]
fn super_in_to_s() {
    check(
        &pair(
            "  name : String\n  private token : Int = 1",
            "  tricks : Int = 0\n  friend : B? = nil\n  def to_s : String\n    \"<#{super}>\"\n  end",
            "b = B.new(name: \"Rex\")\nputs b, B.new(name: \"Bim\", friend: b)",
        ),
        "<B(name: \"Rex\", tricks: 0, friend: nil)>
<B(name: \"Bim\", tricks: 0, friend: <B(name: \"Rex\", tricks: 0, friend: nil)>)>\n",
    );
}

#[test]
fn super_in_equality() {
    check(
        &pair(
            "  name : String",
            "  def ==(other : B) : Bool\n    super || name == other.name\n  end\n  def hash : Int\n    name.hash\n  end",
            "b = B.new(name: \"Rex\")\nputs b == b, b == B.new(name: \"Bim\")
puts b == B.new(name: \"Rex\")",
        ),
        "true\nfalse\ntrue\n",
    );
}

#[test]
fn super_calls_itself_forever() {
    let source = pair(
        "  def f\n    self.f\n  end",
        "  def f\n    super\n  end",
        "B.new.f",
    );
    let (_, message) = execute(&source).1.unwrap();
    assert_eq!(message, "RecursionError: recursion is too deep");
}

// Comparing

const FAMILY: &str = "class Animal
  id : Int = 1
end
class Cat < Animal
end
class Dog < Animal
end
animal = Animal.new
cat = Cat.new
dog = Dog.new
";

#[test]
fn objects_with_a_common_ancestor() {
    check(
        &format!("{FAMILY}all : Array(Animal) = [cat, dog]\nputs cat == dog, all.include?(dog)"),
        "false\ntrue\n",
    );
    check(
        &format!("{FAMILY}puts animal == dog, animal != dog, dog == dog"),
        "false\ntrue\ntrue\n",
    );
    check_panic(
        &format!("{FAMILY}class Order\nend\ndog == Order.new"),
        "dog == Order.new",
        "TypeError: `==` does not work with `Dog` and `Order`",
    );
}

/// `FAMILY` where `Animal` and `Dog` also have these methods.
fn family(animal: &str, dog: &str) -> String {
    let source = FAMILY.replace("  id : Int = 1\n", &format!("  id : Int = 1\n{animal}"));
    source.replace(
        "class Dog < Animal\n",
        &format!("class Dog < Animal\n{dog}"),
    )
}

#[test]
fn equality_of_the_parent() {
    let equal = "  def ==(other : Animal) : Bool\n    puts \"Animal\"\n    id == other.id\n  end\n  def hash : Int\n    id.hash\n  end\n";
    check(
        &format!("{}puts cat == dog", family(equal, "")),
        "Animal\ntrue\n",
    );
    let own = "  def ==(other : Animal) : Bool\n    puts \"Dog\"\n    false\n  end\n  def hash : Int\n    id.hash\n  end\n";
    check(
        &format!("{}puts dog == cat\nputs cat == dog", family(equal, own)),
        "Dog\nfalse\nAnimal\ntrue\n",
    );
}

#[test]
fn equality_only_in_an_heir() {
    let own = "  def ==(other : Dog) : Bool\n    puts \"Dog\"\n    true\n  end\n  def hash : Int\n    id.hash\n  end\n";
    check(
        &format!(
            "{}puts dog == animal, animal == dog, dog == cat, dog == Dog.new",
            family("", own)
        ),
        "Dog\nfalse\nfalse\nfalse\ntrue\n",
    );
}
