// The same as `objects.dzg`.
use std::cell::Cell;
use std::hint::black_box;
use std::rc::Rc;

trait Shape {
    fn x(&self) -> &Cell<i64>;
    fn area(&self) -> i64 {
        0
    }
    fn go(&self, by: i64) {
        self.x().set(self.x().get() + by);
    }
}

struct Plain {
    x: Cell<i64>,
}

struct Square {
    x: Cell<i64>,
    side: i64,
}

struct Rect {
    x: Cell<i64>,
    a: i64,
    b: i64,
}

impl Shape for Plain {
    fn x(&self) -> &Cell<i64> {
        &self.x
    }
}

impl Shape for Square {
    fn x(&self) -> &Cell<i64> {
        &self.x
    }
    fn area(&self) -> i64 {
        self.side * self.side
    }
}

impl Shape for Rect {
    fn x(&self) -> &Cell<i64> {
        &self.x
    }
    fn area(&self) -> i64 {
        self.a * self.b
    }
}

struct Node {
    key: i64,
    left: Option<Box<Node>>,
    right: Option<Box<Node>>,
}

impl Node {
    fn new(key: i64) -> Self {
        Node {
            key,
            left: None,
            right: None,
        }
    }

    fn add(&mut self, value: i64) {
        let child = if value < self.key {
            &mut self.left
        } else {
            &mut self.right
        };
        match child {
            None => *child = Some(Box::new(Node::new(value))),
            Some(child) => child.add(value),
        }
    }

    fn sum(&self) -> i64 {
        let of = |child: &Option<Box<Node>>| child.as_ref().map_or(0, |child| child.sum());
        of(&self.left) + self.key + of(&self.right)
    }
}

fn calls(passes: i64) -> i64 {
    let mut shapes: Vec<Rc<dyn Shape>> = Vec::new();
    for i in 0..100 {
        let x = Cell::new(i);
        shapes.push(match i % 3 {
            0 => Rc::new(Plain { x }),
            1 => Rc::new(Square { x, side: i }),
            _ => Rc::new(Rect { x, a: i, b: 2 }),
        });
    }
    let mut total = 0;
    for _ in 0..passes {
        for shape in &shapes {
            shape.go(1);
            total += shape.area() + shape.x().get();
        }
    }
    total
}

fn short(count: i64) -> i64 {
    let mut total = 0;
    for i in 0..count {
        let shape: Rc<dyn Shape> = Rc::new(Square {
            x: Cell::new(i),
            side: i % 10,
        });
        total += black_box(&shape).area();
    }
    total
}

fn tree(count: i64) -> i64 {
    let mut root = Node::new(50_000);
    let mut key = 1;
    for _ in 0..count {
        key = key * 16_807 % 2_147_483_647;
        root.add(key % 100_000);
    }
    root.sum()
}

fn main() {
    println!("{}\n{}\n{}", calls(400_000), short(5_000_000), tree(200_000));
}
