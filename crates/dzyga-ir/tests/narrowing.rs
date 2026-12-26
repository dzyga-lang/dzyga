//! After a check a variable with a type `T?` is `T`.

use dzyga_ir::lower;
use dzyga_syntax::parse;

const START: &str = "\
error NotFound
end
error Bad
end
class Node
  name : String = \"\"
  parent : Node? = nil
end
class User
  name : String = \"\"
  city : String? = nil
  def active? : Bool
    true
  end
end
def load : Int?
  nil
end
def fetch(n : Int) : Int raises Bad
  raise Bad if n == 1
  n
end
ready = true
user : User? = nil
x : Int? = nil
f : (() -> nil)? = nil
";

/// Code with errors and their texts.
fn errors(code: &str) -> Vec<(String, String)> {
    let source = format!("{START}{code}");
    let lowered = lower(&parse(&source).unwrap());
    lowered.program.unwrap();
    let errors = lowered.type_errors.into_iter();
    let errors = errors.map(|e| (source[e.span.start..e.span.end].to_string(), e.message));
    errors.collect()
}

#[track_caller]
fn check_ok(code: &str) {
    assert_eq!(errors(code), [], "{code}");
}

/// Each place can be `nil`, and there are no other errors.
#[track_caller]
fn check_nil(code: &str, places: &[&str]) {
    let found = errors(code);
    let at: Vec<&str> = found.iter().map(|(at, _)| at.as_str()).collect();
    assert_eq!(at, places, "{code}: {found:?}");
    for (_, message) in found {
        assert!(message.contains("can be `nil`"), "{code}: {message}");
    }
}

#[test]
fn inside_if_and_below_it() {
    check_ok("if user\n  puts user.name\nend");
    check_nil("if user\n  puts 1\nend\nputs user.name", &["user"]);
    check_ok("puts user.name if user\nputs user ? user.name : \"\"");
    check_ok("if ready\n  puts 1\nelsif user != nil\n  puts user.name\nend");
    check_ok("if user\n  if user\n    puts user.name\n  end\nend");
}

#[test]
fn unless() {
    check_ok("unless user\n  puts 1\nelse\n  puts user.name\nend");
    check_nil(
        "unless user\n  puts user.name\nelse\n  puts 1\nend",
        &["user"],
    );
    check_ok("unless user == nil\n  puts user.name\nend");
    check_ok("puts user.name unless user == nil");
    check_ok("unless user == nil || !ready\n  puts user.name\nend");
    check_ok("def greet(user : User?) : String\n  return \"guest\" unless user\n  user.name\nend");
    check_ok("def size(x : Int?) : Int\n  unless x\n    return 0\n  end\n  x + 1\nend");
}

#[test]
fn early_exit() {
    let greet = |exit: &str| {
        format!("def greet(user : User?) : String\n  {exit}\n  \"Hello, #{{user.name}}!\"\nend")
    };
    check_ok(&greet("return \"Hello, guest!\" if user == nil"));
    check_ok(&greet("return \"Hello, guest!\" if !user"));
    check_ok(&greet("panic(\"no\") if user == nil"));
    check_ok(&greet("exit if user == nil"));
    check_ok(&greet("if user == nil\n    puts 1\n    return \"\"\n  end"));
    check_nil(&greet("puts 1 if user == nil"), &["user"]);
    check_ok("while ready\n  next if user == nil\n  puts user.name\nend");
    check_ok("while ready\n  break if user == nil\n  puts user.name\nend");
}

#[test]
fn else_branch() {
    check_ok("if user == nil\n  puts 1\nelse\n  puts user.name\nend");
    check_nil("if user == nil\n  puts user.name\nend", &["user"]);
    check_ok("if !(nil != user)\n  puts 1\nelse\n  puts user.name\nend");
}

#[test]
fn right_part_sees_the_left_one() {
    check_ok("puts user && user.active?\nputs user == nil || user.active?");
    check_nil("puts user || user.active?", &["user"]);
    check_ok("y = load\nputs x + y if x && y\nputs 1 if !x || !y || x + y > 3");
    check_nil("y = load\nputs x + y if x || y", &["x"]);
    check_ok("y = load\nif x == nil || y == nil\n  puts 1\nelse\n  puts x + y\nend");
}

#[test]
fn exit_on_the_right() {
    let show =
        |check: &str| format!("def show(x : Int?) raises NotFound\n  {check}\n  puts x + 1\nend");
    check_ok(&show("x || raise NotFound"));
    check_ok(&show("x || panic(\"no\")"));
    check_ok(&show("x == nil && raise NotFound"));
    check_nil(&show("x && raise NotFound"), &["x"]);
}

#[test]
fn after_a_loop() {
    check_ok("while x == nil\n  x = load\nend\nputs x + 1");
    check_nil(
        "while x == nil\n  x = load\n  break if ready\nend\nputs x + 1",
        &["x"],
    );
    check_ok("while true\n  x = load\n  break if x\nend\nputs x + 1");
}

/// The variable of `for` is another one, whatever happens to it.
#[test]
fn a_loop_with_a_variable_of_the_same_name() {
    let after = |code: &str| format!("if x\n  {code}\n  puts x + 1\nend");
    check_ok(&after("for x in [1, 2]\n    puts x\n  end"));
    check_ok(&after("for x in [1, 2]\n    x += 1\n  end"));
    check_ok(&after("for (x, y) in [(1, 2)]\n    x, y = (y, x)\n  end"));
    check_ok(&after(
        "while ready\n    for x in [1, 2]\n      x += 1\n    end\n    puts x + 1\n  end",
    ));
    check_ok(&after(
        "[1].each do |i|\n    for x in [1, 2]\n      x += 1\n    end\n    puts x + 1\n  end",
    ));
    check_ok(&after(
        "g = ->() do\n    for x in [1, 2]\n      x += 1\n    end\n  end\n  g.call",
    ));
    // Its own changes still matter inside.
    let inside = |code: &str| format!("for x in [1, nil]\n  next unless x\n  {code}\nend");
    check_ok(&inside("puts x + 1"));
    check_nil(
        &inside("while ready\n    puts x + 1\n    x = load\n  end"),
        &["x"],
    );
    check_nil(
        &inside("g = ->() { x = nil }\n  g.call\n  puts x + 1"),
        &["x"],
    );
    // And a change of the outer one next to the loop.
    check_nil(
        "if x\n  while ready\n    puts x + 1\n    for x in [1]\n      puts x\n    end\n    x = load\n  \
         end\nend",
        &["x"],
    );
}

#[test]
fn field_is_not_narrowed() {
    let code = "admin = User.new\nif admin.city\n  puts admin.city.size\nend";
    check_nil(code, &["admin.city"]);
    let message = &errors(code)[0].1;
    assert!(message.contains("`city = admin.city`"), "{message}");
    check_ok("admin = User.new\ncity = admin.city\nputs city.size if city");
}

#[test]
fn assignment_sets_the_type() {
    check_nil("if x\n  x = nil\n  puts x + 1\nend", &["x"]);
    check_ok("x = 5\nputs x + 1");
    check_nil("x = 5\nx = load\nputs x + 1", &["x"]);
    check_ok("y : Int? = 5\nputs y + 1");
    check_nil("if ready\n  x = 5\nend\nputs x + 1", &["x"]);
    check_ok("if ready\n  x = 5\nelse\n  x = 6\nend\nputs x + 1");
    check_ok("x ??= 5\nputs x + 1");
    check_nil("x ??= load\nputs x + 1", &["x"]);
}

#[test]
fn loop_that_changes_the_name() {
    let code = "x = 5\nif x\n  while ready\n    puts x + 1\n    x = nil\n  end\nend";
    check_nil(code, &["x"]);
    check_nil("x = 5\n[1].each { |n| x = nil }\nputs x + 1", &["x"]);
    check_nil("x = 5\nfor i in 1..2\n  puts x + i\n  x = nil\nend", &["x"]);
    check_nil("x = 5\nloop {\n  puts x + 1\n  x = nil\n}", &["x"]);
    check_ok("x = 5\nfor i in 1..2\n  puts x + i\nend\nputs x + 1");
    check_ok("node : Node? = Node.new\nwhile node\n  puts node.name\n  node = node.parent\nend");
}

#[test]
fn rescue_and_finally() {
    let code = "x = 5\nbegin\n  puts 1\nfinally\n  x = nil if ready\nend\nputs x + 1";
    check_nil(code, &["x"]);
    let code = |body: &str, end: &str| {
        format!(
            "if x\n  begin\n    {body}\n    puts try fetch(1)\n  {end}\n    puts x + 1\n  end\nend"
        )
    };
    check_nil(&code("x = nil", "rescue Error"), &["x"]);
    check_ok(&code("puts x + 1", "rescue Error"));
    check_nil(
        &code("x = nil", "rescue Error\n    puts 1\n  finally"),
        &["x"],
    );
    check_ok("begin\n  x = try fetch(2)\nrescue Error\n  x = 5\nend\nputs x + 1");
    check_nil(
        "begin\n  x = try fetch(2)\nrescue Error\n  puts 1\nend\nputs x + 1",
        &["x"],
    );
    let code =
        "while true\n  begin\n    x = 5\n    break\n  finally\n    x = nil\n  end\nend\nputs x + 1";
    check_nil(code, &["x"]);
}

#[test]
fn lambda_that_changes_the_name() {
    let code = "f = ->() { x = nil }\nif x\n  f.call\n  puts x + 1\nend";
    // The type of the lambda is known after the assignment.
    check_nil(code, &["x"]);
    let code =
        "for i in 1..2\n  if x\n    f?.call\n    puts x + 1\n  end\n  f = ->() { x = nil }\nend";
    check_nil(code, &["x"]);
}

#[test]
fn lambda_that_reads_the_name() {
    check_ok("if x\n  f = ->() { puts x + 1 }\nend");
    check_nil("if x\n  f = ->() { puts x + 1 }\nend\nx = nil", &["x"]);
    let code = "for i in 1..3\n  x = nil if i == 2\n  f?.call\n  if x\n    f = ->() { puts x + 1 }\n  end\nend";
    check_nil(code, &["x"]);
    // The variable is new on each pass.
    let code = "for i in 1..3\n  y : Int? = i\n  if y\n    f = ->() { puts y + 1 }\n  end\nend";
    check_ok(code);
    // While the first lambda works, the second one can be called.
    let code = "g : (() -> nil)? = nil\nf = ->() {\n  if x\n    g?.call\n    puts x + 1\n  end\n}\n\
                g = ->() { x = nil }";
    check_nil(code, &["x"]);
}

#[test]
fn chains_and_coalescing_change_the_name_only_sometimes() {
    check_nil("puts load ?? (if true then x = 5 end)\nputs x + 1", &["x"]);
    check_nil(
        "puts ready && (if true then x = 5 end) == nil\nputs x + 1",
        &["x"],
    );
    let arg = "(if true then x = 5 end) == nil ? \"a\" : \"b\"";
    check_nil(
        &format!("puts user?.name.sub({arg}, \"\")\nputs x + 1"),
        &["x"],
    );
}

#[test]
fn branch_that_takes_nil() {
    check_ok("case x\n  in nil then puts 0\n  in _ then puts x + 1\nend");
    check_ok("def show(n : Int?) : Int\n  in nil then 0\n  in n then n + 1\nend");
    check_nil(
        "case x\n  in 0 then puts 0\n  in _ then puts x + 1\nend",
        &["x"],
    );
}
