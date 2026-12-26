//! `invariant` in compiled programs.

use super::*;

const ACCOUNT: &str = r##"class Account
  private balance : Int
  writable limit : Int = 100
  owner : Owner? = nil
  invariant balance >= 0
  invariant balance <= limit
  def withdraw(n : Int = 1) : Int
    balance -= n
    balance
  end
  def twice(n : Int)
    withdraw(n)
    balance += 2 * n
    withdraw(n)
  end
  def link(o : Owner)
    self.owner = o
  end
  def to_s : String
    balance -= 0
    "Acc #{balance}"
  end
  private def raw(n : Int)
    balance = n
  end
  def poke(other : Account, n : Int)
    other.raw(n)
  end
  def [](i : Int) : Int
    balance + i
  end
  def +(other : Account) : Account
    Account.new(balance: balance + other.balance)
  end
  def <=>(other : Account) : Int
    balance <=> other.balance
  end
end
class Owner
  a : Account
end
"##;

#[test]
fn broken_invariant() {
    for (i, code) in [
        r##"a = Account.new(balance: 10)
puts a.withdraw(3), a, a.withdraw
a.twice(3)
puts a, a[5], a + a, a < a, a <= a, [a]
a.withdraw(50)"##,
        r##"puts Account.new(balance: 1)
Account.new(balance: -1)"##,
        r##"a = Account.new(balance: 50)
a.limit = 60
puts a.limit
a.limit = 10"##,
        r##"a = Account.new(balance: 50)
b = Account.new(balance: 5)
b.poke(a, -5)
puts "poked"
puts a.limit
puts a"##,
        r##"a = Account.new(balance: 50)
a + a + a"##,
    ]
    .into_iter()
    .enumerate()
    {
        let (code, _, errors) = same(&format!("invariant{i}"), &format!("{ACCOUNT}{code}"));
        assert_eq!(code, Some(1), "{errors}");
        assert!(
            errors.contains("InvariantError: contract of `Account` is broken"),
            "{errors}"
        );
    }
}

/// The parent has its own conditions, and they are checked first.
#[test]
fn invariant_of_the_parent() {
    let source = r##"class P
  writable n : Int
  invariant n < 10
  def grow
    n += 1
  end
end
class H < P
  k : Int = 0
  invariant k < 3
  def grow
    super
    k += 1
  end
  def same : Int
    k
  end
end
p : P = H.new(n: 1)
p.grow
p.grow
puts p
p2 = P.new(n: 8)
p2.grow
puts p2
p.grow"##;
    let (code, output, errors) = same("invariant_parent", source);
    assert_eq!((code, &*output), (Some(1), "H(n: 3, k: 2)\nP(n: 9)\n"));
    assert!(
        errors.contains("is broken after `H.grow`: `invariant k < 3`"),
        "{errors}"
    );
}

#[test]
fn invariant_is_not_checked_inside() {
    let source = r##"class Range2
  writable from : Int = 0
  writable to : Int = 1
  invariant from <= to
  def move(by : Int)
    from += by
    show
    to += by
  end
  def show
    puts from, to
  end
  def both(other : Range2)
    other.from = 0
    from = 100
    other.move(3)
    from = to
  end
end
r = Range2.new
r.move(5)
r.both(Range2.new)
puts r"##;
    same_with_gc("invariant_inside", source);
}

#[test]
fn panic_in_a_condition() {
    let class = r##"class A
  writable n : Int = 1
  invariant fine(n)
  invariant 10 / n > 0
  def fine(k : Int) : Bool
    100 / (k - 5) != 25
  end
  def zero
    n = 0
  end
end
"##;
    for (i, code) in [
        "a = A.new\na.zero",
        "a = A.new\na.n = 0",
        "A.new(n: 0)",
        "A.new(n: 9)",
    ]
    .into_iter()
    .enumerate()
    {
        let (code, _, errors) = same(&format!("invariant_panic{i}"), &format!("{class}{code}"));
        assert_eq!(code, Some(1), "{errors}");
    }
}
