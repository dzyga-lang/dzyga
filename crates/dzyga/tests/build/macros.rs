//! Macros.

use super::*;

#[test]
fn macros() {
    let output = same_done(
        "macros",
        "macro double(x)\n  quote\n    y = $x\n    y + y\n  end\nend\n\
         macro twice(&body)\n  quote\n    $body\n    $body\n  end\nend\n\
         macro getters(names)\n  names.value.map do |name|\n    quote\n      \
         def $(\"#{name}_next\") : Int\n        $(name) + 1\n      end\n    end\n  end\nend\n\
         struct Point\n  x : Int\n  y : Int\n  getters [:x, :y]\nend\n\
         def f(a : Int) : Int\n  y = 1\n  double(a) * 2 + y\nend\n\
         twice do\n  puts f(3)\nend\np = Point.new(x: 1, y: 5)\nputs p.x_next, p.y_next",
    );
    assert_eq!(output, "13\n13\n2\n6\n");
}

#[test]
fn panic_in_the_code_of_a_macro() {
    let source = "macro part(x)\n  quote\n    1 / $x\n  end\nend\ndef f(a : Int) : Int\n  \
                  part(a)\nend\nputs f(1)\nputs f(0)";
    same_panic("macro_panic", source, "7:3", "division by zero");
    let source = source.replace("1 / $x", "$x.foo");
    check_errors("macro_type", &source, &[("7:3", "macro `part`")]);
}
