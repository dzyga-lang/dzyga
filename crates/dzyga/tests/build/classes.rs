//! Classes: what compiles and what does not yet. What objects do is in `objects.rs`.

use super::*;

#[test]
fn examples_with_classes() {
    for name in [
        "classes",
        "inheritance",
        "fields",
        "modules",
        "enums",
        "generics",
        "short_forms",
    ] {
        let source = fs::read_to_string(repo(&format!("examples/{name}.dzg"))).unwrap();
        let expected = fs::read_to_string(repo(&format!("examples/{name}.out"))).unwrap();
        assert_eq!(same_with_gc(&format!("example_{name}"), &source), expected);
    }
}

#[test]
fn class_in_a_branch() {
    let source = r##"class Animal
  name : String = "x"
end
class Dog < Animal
  age : Int = 3
end
class Puppy < Dog
end
def what(animal : Animal?) : String
  case animal
  in _ : Puppy then "puppy"
  in dog : Dog then "dog #{dog.age}"
  in a : Animal then "animal #{a.name}"
  in nil then "nobody"
  end
end
puts what(Animal.new), what(Dog.new(age: 5)), what(Puppy.new), what(nil)"##;
    same_with_gc("class_branch", source);
}

const HEIR: &str = r##"class Animal
  def voice
    puts "?"
  end
end
class Fish < Animal
  def voice
    puts({1 => 2})
  end
end
"##;

#[test]
fn unused_heir_does_not_matter() {
    let source = format!("{HEIR}animal = Animal.new\nanimal.voice");
    assert_eq!(same_done("unused_heir", &source), "?\n");
}

#[test]
fn method_of_an_heir_that_is_not_supported() {
    let source = format!("{HEIR}animal : Animal = Fish.new\nanimal.voice");
    check_errors(
        "bad_heir",
        &source,
        &[("8:10", "not supported yet: a hash")],
    );
}

#[test]
fn not_supported_yet() {
    for (name, source, place, what) in [
        (
            "include",
            "class P\n  include Comparable\n  x : Int = 1\n  def <=>(o : P) : Int\n    x <=> o.x\n  \
             end\nend\np = P.new\nputs p < p",
            "2:11",
            "`include`",
        ),
        (
            "memoized",
            "class A\n  @memoized\n  def f : Int\n    1\n  end\nend\nputs A.new.f",
            "2:3",
            "`@memoized`",
        ),
        (
            "hash",
            "class A\nend\nputs A.new.hash",
            "3:6",
            "method `hash` of class `A`",
        ),
        (
            "own_hash",
            "class A\n  def ==(o : A) : Bool\n    true\n  end\n  def hash : Int\n    1\n  end\nend\n\
             puts A.new.hash",
            "9:6",
            "method `hash` of class `A`",
        ),
        (
            "raises",
            "error Bad\nend\nclass A\n  def f raises Bad\n    raise Bad.new\n  end\nend\nA.new.f",
            "5:5",
            "`raise`",
        ),
        (
            "hash_field",
            "class A\n  h : Hash(Int, Int) = {1 => 2}\nend\nA.new",
            "2:7",
            "type `Hash(Int, Int)`",
        ),
        (
            "block",
            "class A\n  def f(&b : Int -> Int) : Int\n    b.call(1)\n  end\nend\nclass B < A\n  \
             def f(&b : Int -> Int) : Int\n    b.call(2)\n  end\nend\na : A = B.new\n\
             puts a.f { |x| x }",
            "12:6",
            "a call with a block",
        ),
    ] {
        let folder = save(&format!("class_no_{name}"), source);
        let (code, output, errors) = dzyga(&folder, &["build", "a.dzg"]);
        assert_eq!((code, &*output), (Some(1), ""), "{errors}");
        let expected = format!("a.dzg:{place}: not supported yet: {what}");
        assert!(errors.contains(&expected), "{name}\n{errors}");
        assert_eq!(files(&folder), ["a.dzg"]);
    }
}

/// Errors of types come out as usual, there is no crash.
#[test]
fn names_that_the_class_does_not_have() {
    let class = "class A\n  n : Int = 1\nend\na = A.new\n";
    for (i, code) in [
        "a.dup",
        "a.nope = 3",
        "a.nope += 3",
        "a[0]",
        "a[0] = 2",
        "a.f { 1 }",
    ]
    .into_iter()
    .enumerate()
    {
        let folder = save(&format!("class_wrong{i}"), &format!("{class}{code}"));
        let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
        assert_eq!(code, Some(1), "{errors}");
        assert!(errors.starts_with("a.dzg:5:1: `A` has no "), "{errors}");
    }
}

#[test]
fn block_of_a_method_that_heirs_do_not_change() {
    let source = r##"class Bag
  items : Array(Int) = [1, 2, 3]
  def each(&block : Int -> Int) : Int
    total = 0
    for item in items
      total += block.call(item)
    end
    total
  end
end
class Big < Bag
  extra : Int = 5
end
bag : Bag = Big.new
puts bag.each { |x| x * 2 }, Bag.new.each { |x| x + 1 }"##;
    same_with_gc("class_block", source);
}

/// An array of objects of different classes, a method with `forall`.
#[test]
fn method_with_own_types() {
    let source = r##"class A
  def id(x : T) : T forall T
    x
  end
end
class B < A
  def id(x : T) : T forall T
    puts "B"
    x
  end
end
for a in [A.new, B.new]
  puts a.id(1), a.id("s")
end"##;
    same_with_gc("class_forall", source);
}

#[test]
fn internal_and_private() {
    let source = r##"module Shop
  internal class Till
    private total : Int = 1
    internal def add
      grow(2)
    end
    def sum : Int
      total
    end
    private def grow(n : Int)
      total += n
    end
  end
  def total : Int
    till = Till.new
    till.add
    till.sum
  end
end
puts Shop.total"##;
    assert_eq!(same_done("class_internal", source), "3\n");
}

/// Objects can change, so a constant cannot hold them: the error is the same as in `run`.
#[test]
fn object_in_a_constant() {
    let class = "class A\n  n : Int = 1\nend\nstruct S\n  a : A\nend\n";
    for (i, code) in ["X = A.new", "X = [A.new]", "X = S.new(a: A.new)"]
        .into_iter()
        .enumerate()
    {
        let folder = save(
            &format!("class_constant{i}"),
            &format!("{class}{code}\nputs X"),
        );
        let built = dzyga(&folder, &["build", "a.dzg"]);
        assert_eq!(built, dzyga(&folder, &["run", "a.dzg"]));
        assert_eq!(built.0, Some(1));
        let expected = "constant `X` cannot hold an object of class `A`";
        assert!(built.2.contains(expected), "{}", built.2);
    }
}

#[test]
fn decorators_of_methods() {
    let source = r##"decorator loud(word : String)
  around do |call|
    puts "#{word} #{call.name}"
    call.run
  end
end
class A
  n : Int = 2
  @loud("a")
  def f(x : Int) : Int
    x * n
  end
end
class B < A
  @loud("b")
  def f(x : Int) : Int
    super + 1
  end
end
for a in [A.new, B.new]
  puts a.f(3)
end"##;
    same_with_gc("class_decorators", source);
}
