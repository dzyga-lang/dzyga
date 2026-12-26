//! Memory of arrays and objects.

use super::*;

/// Builds the program and gives how much memory it takes at most, in MB.
#[track_caller]
pub fn memory(name: &str, source: &str, expected: &str) -> usize {
    let folder = save(name, source);
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""), "{source}");
    // It prints what `getrusage` tells about the program.
    let mut command = Command::new("/usr/bin/time");
    let mac = cfg!(target_os = "macos");
    let command = if mac {
        command.arg("-l")
    } else {
        command.args(["-f", "%M"])
    };
    let out = command.arg(folder.join("a")).output().unwrap();
    let (code, output, notes) = outcome(out);
    assert_eq!((code, &*output), (Some(0), expected), "{notes}");
    let line = if mac {
        let mut lines = notes.lines();
        lines.find(|line| line.contains("maximum resident set size"))
    } else {
        notes.lines().last()
    };
    let size = line.and_then(|line| line.split_whitespace().next());
    let size: usize = size.unwrap().parse().unwrap();
    size / if mac { 1 << 20 } else { 1 << 10 }
}

const MAKE: &str = "\
def total(items : borrow Array(Int)) : Int
  items.size
end
def make(n : Int) : Int
  items : Array(Int) = []
  for i in 0...1000
    items << i
  end
  return items[n] if n % 2 == 0
  items.size
end
";

#[test]
fn memory_of_arrays_is_freed() {
    let thousand = (0..1000).map(|n| n.to_string()).collect::<Vec<_>>();
    let thousand = format!("[{}]", thousand.join(", "));
    let passes = "sum = 0\nfor n in 0...100_000\n  ";
    for (name, code, expected) in [
        ("calls", format!("{MAKE}{passes}sum += make(n % 10)\nend\nputs sum"), "50200000\n"),
        (
            "temporary",
            format!("{MAKE}{passes}sum += total({thousand})\nend\nputs sum"),
            "100000000\n",
        ),
        (
            "branches",
            format!(
                "{MAKE}{passes}items = if n % 2 == 0\n    {thousand}\n  else\n    {thousand}\n  \
                 end\n  sum += total(n % 3 == 0 ? {thousand} : [n]) + items[1]\nend\nputs sum"
            ),
            "33500666\n",
        ),
        (
            "loops",
            format!(
                "def find(n : Int) : Int\n  for i in {thousand}\n    break if n % 2 == 0\n    \
                 for j in {thousand}\n      return i + j if j == 3\n    end\n  end\n  0\nend\n\
                 {passes}sum += find(n)\nend\nputs sum"
            ),
            "150000\n",
        ),
        (
            "body",
            "sum = 0\nn = 0\nwhile n < 100_000\n  n += 1\n  items : Array(Int) = []\n  \
             for i in 0...1000\n    items << i\n  end\n  next if n % 2 == 0\n  sum += items[5]\nend\n\
             puts sum"
                .into(),
            "250000\n",
        ),
    ] {
        let size = memory(&format!("memory_{name}"), &code, expected);
        assert!(size < 100, "{name}: {size} MB");
    }
}

#[test]
fn memory_of_texts_is_freed() {
    // Most of these texts are never printed: the function ends in the middle of the line.
    let source = "\
def f(items : borrow Array(Int), n : Int) : Int
  puts \"#{\"#{items}\"} #{if n % 100 != 0 then return 1 else 2 end}\"
  0
end
items : Array(Int) = []
for n in 0...1000
  items << n
end
sum = 0
for n in 0...100_000
  sum += f(items, n)
end
puts sum == 99_000";
    let folder = save("memory_texts_run", source);
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
    let (_, output, _) = program(&folder, "a");
    assert!(output.ends_with("\ntrue\n"));
    let size = memory("memory_texts", source, &output);
    assert!(size < 100, "{size} MB");
}

/// Real arrays do not grow that much in a test, so the first place here is for a huge one.
#[test]
fn no_memory_for_an_array() {
    let folder = save(
        "no_memory",
        "items : Array(Int) = []\nputs 1\nitems << 5\nputs 2",
    );
    // In the first case the number of bytes does not fit in `Int`, in the second nobody has them.
    for room in ["4611686018427387904", "576460752303423488"] {
        let sed = format!("s/\\(umax.*\\) i64 4)/\\1 i64 {room})/");
        assert_eq!(changed(&folder, &sed, ""), done(""));
        let (code, output, errors) = program(&folder, "a");
        assert_eq!((code, &*output), (Some(1), "1\n"), "{errors}");
        let expected = format!(
            "a.dzg:3:1: not enough memory for an array: it needs a place for {room} elements"
        );
        assert!(errors.starts_with(&expected), "{errors}");
    }
}

#[test]
fn sanitizer_finds_memory_that_is_freed_twice() {
    let source = "a = [1, 2]\na << 3\nputs a";
    let folder = save("sanitizer", source);
    let built = sanitized(&folder, "");
    if built.0 != Some(0) {
        // This `clang` came without the sanitizer.
        assert!(built.2.contains("asan"), "{}", built.2);
        return;
    }
    assert_eq!(program(&folder, "a"), done("[1, 2, 3]\n"));
    let twice = "/^  call void @free/p";
    assert_eq!(sanitized(&folder, twice), done(""));
    let (code, _, errors) = program(&folder, "a");
    assert_ne!(code, Some(0));
    assert!(errors.contains("attempting double-free"), "{errors}");
}

#[test]
fn arrays_from_blocks_are_freed() {
    let source = |passes: usize| {
        format!(
            "items = (0...100).to_a\nsum = 0\nfor n in 0...{passes}\n  \
             sum += items.map {{ |x| x + n }}.select {{ |x| x >= n }}.size\nend\nputs sum"
        )
    };
    let few = memory("blocks_few", &source(1000), "100000\n");
    let many = memory("blocks_many", &source(1_000_000), "100000000\n");
    assert!(many <= few + 2, "{few} MB and {many} MB");
}

/// A block can leave while the new array is not ready yet.
#[test]
fn arrays_are_freed_when_a_block_leaves() {
    let source = |passes: usize| {
        format!(
            r##"
def pick(items : borrow Array(Int), n : Int) : Int
  items.select do |x|
    return x if x == n % 100
    true
  end
  0
end
def keyed(items : borrow Array(Int), n : Int) : Int
  items.map {{ |x| x + 1 }}.sort_by do |x|
    return x if x == n % 100
    -x
  end
  0
end
items = (0...100).to_a
sum = 0
for n in 0...{passes}
  items.map do |x|
    break if x == 50
    x + n
  end
  sum += pick(items, n) + keyed(items, n)
  items.each_slice(7) do |part|
    break if part[0] > 40
    sum += part.size
  end
  items.map {{ |x| x + n }}.each {{ |x| break if x > n + 30 }}
  items.flat_map do |x|
    break if x == 60
    [x, x]
  end
  loop do
    more = items.map {{ |x| x * 2 }}
    sum += more.size
    break if n % 2 == 0
    more << 1
    break
  end
end
puts sum
"##
        )
    };
    let few = memory("leaving_few", &source(1000), "241000\n");
    let many = memory("leaving_many", &source(200_000), "48200000\n");
    assert!(many <= few + 2, "{few} MB and {many} MB");
}

/// The same program with a different number of passes takes the same memory.
#[track_caller]
fn stays_small(name: &str, code: &str, [few, many]: [u32; 2]) {
    let sizes = [few, many].map(|count| {
        let source = code.replace("COUNT", &count.to_string());
        memory(&format!("{name}_{count}"), &source, &format!("{count}\n"))
    });
    assert!(sizes[1] <= sizes[0] + 8, "{sizes:?} MB");
}

#[test]
fn memory_of_objects_is_used_again() {
    let class = "class User\n  name : String\n  tags : Array(Int)\nend\n";
    let code = "sum = 0\nfor i in 0...COUNT\n  user = User.new(name: \"user #{i}\", tags: [i, 2])\n  \
                sum += user.tags.size - 1\nend\nputs sum";
    stays_small("objects", &format!("{class}{code}"), [100_000, 5_000_000]);
}

#[test]
fn rings_are_freed() {
    let class = "class Pair\n  writable other : Pair? = nil\n  n : Int = 1\nend\n";
    let code = "sum = 0\nfor i in 0...COUNT\n  a = Pair.new\n  b = Pair.new(other: a)\n  a.other = b\n  \
                sum += b.n\nend\nputs sum";
    stays_small("rings", &format!("{class}{code}"), [100_000, 3_000_000]);
}
