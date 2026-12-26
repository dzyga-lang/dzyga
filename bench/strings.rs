//! The same as `strings.dzg`.

struct User {
    name: String,
    city: String,
}

impl User {
    fn line(&self) -> String {
        format!("{};{}", self.name, self.city)
    }
}

fn words(count: i64) -> usize {
    let mut size = 0;
    for i in 0..count {
        let text = format!("user {}", i % 1000);
        if text.ends_with('7') {
            size += text.chars().count();
        }
        if text.to_uppercase() == "USER 500" {
            size += 1;
        }
    }
    size
}

fn records(count: i64) -> usize {
    let mut users: Vec<User> = Vec::new();
    let mut found = 0;
    for i in 0..count {
        let user = User {
            name: format!("name{i}"),
            city: format!("city{}", i % 10),
        };
        let line = user.line();
        let parts: Vec<String> = line.split(';').map(String::from).collect();
        if parts[1] == "city3" {
            found += 1;
        }
        if i % 100 == 0 {
            users.push(user);
        }
    }
    found + users.len()
}

fn pages(count: i64) -> usize {
    let page = "0123456789".repeat(20);
    let mut size = 0;
    for i in 0..count {
        let text = format!("{page}{}", i % 10);
        size += text.chars().count();
    }
    size
}

fn main() {
    println!(
        "{}\n{}\n{}",
        words(2_000_000),
        records(500_000),
        pages(1_000_000)
    );
}
