//! `type Rows = ...`: the compiled program does the same as the interpreter.

use super::*;

#[test]
fn second_names_of_types() {
    let code = "type Rows = Array(Int)\ntype Pairs(T) = Array((T, T))\ntype Act = Int -> Int\n\
                type Maybe = Int?\nstruct OrderId(Int)\ntype Code = OrderId\n\
                struct User\n  name : String\n  type Tags = (Int, Int)\n  tags : Tags\nend\n\
                type Member = User\n\
                def total(rows : Rows) : Int\n  sum = 0\n  for n in rows\n    sum += n\n  end\n  \
                sum\nend\n\
                def first(pairs : Pairs(T)) : T? forall T\n  \
                for pair in pairs\n    a, b = pair\n    return a\n  end\n  nil\nend\n\
                def run(&act : Act) : Int\n  act.call(4)\nend\n\
                def size(tags : User::Tags) : Int\n  a, b = tags\n  a + b\nend\n\
                x : Maybe = first([(1, 2)])\nputs total([1, 2]), x ?? 0, run { |n| n + 1 }\n\
                user = Member.new(name: \"Anya\", tags: (1, 3))\nputs user.name, size(user.tags)\n\
                class Cart\n  type Rows = Array(Code)\n  rows : Rows = []\n  \
                def add(code : Code)\n    rows << code\n  end\nend\ntype Basket = Cart\n\
                basket : Basket = Basket.new\nbasket.add(Code.new(8))\nputs basket\n\
                case Code.new(7)\nin Code(n) then puts n\nend";
    assert_eq!(
        same_done("type_names", code),
        "3\n1\n5\nAnya\n4\nCart(rows: [OrderId(8)])\n7\n"
    );
}
