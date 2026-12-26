// Written by `dzyga`: runs functions of the crate `user` for a program in Dzyga. Any change here
// is lost. The other side is `dzyga-interp/src/rust.rs`, it says what a call and an answer are.
#![allow(warnings)]

use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::net::UnixStream;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{mpsc, Mutex};

/// How long one answer can be.
const MAX_SIZE: usize = 256 << 20;

/// The place of the last `panic!` of the main thread.
static PLACE: Mutex<String> = Mutex::new(String::new());

extern "C" {
    fn dup2(from: i32, to: i32) -> i32;
}

fn main() {
    let socket = std::io::stdin().as_fd().try_clone_to_owned();
    let mut socket = UnixStream::from(socket.expect("there is a socket instead of the input"));
    // The input of the program is not for Rust.
    let nothing = std::fs::File::open("/dev/null").expect("it is always there");
    unsafe { dup2(nothing.as_raw_fd(), 0) };
    drop(nothing);

    let main = std::thread::current().id();
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().id() != main {
            return usual(info);
        }
        let place = info.location().map(|place| place.to_string());
        let place = place.map(|place| format!(" ({})", place.strip_prefix(FOLDER).unwrap_or(&place)));
        *PLACE.lock().unwrap_or_else(|error| error.into_inner()) = place.unwrap_or_default();
    }));

    // Reads all the time: `dzyga` can write a long call only if somebody reads it, and the end of
    // the socket means that nobody needs this process, whatever it is doing.
    let (send, calls) = mpsc::channel();
    let mut input = socket.try_clone().expect("the socket is open");
    std::thread::spawn(move || {
        while let Some(call) = next_call(&mut input) {
            let _ = send.send(call);
        }
        std::process::exit(0);
    });
    for bytes in calls {
        let mut answer = Vec::new();
        let run = AssertUnwindSafe(|| {
            let from = &mut &bytes[..];
            let number = u32::from_le_bytes(take(from));
            call(number, from, &mut answer);
        });
        if let Err(reason) = catch_unwind(run) {
            let text = match (reason.downcast_ref::<&str>(), reason.downcast_ref::<String>()) {
                (Some(text), _) => text,
                (_, Some(text)) => text.as_str(),
                _ => "panic without a text",
            };
            let place = PLACE.lock().map(|mut place| std::mem::take(&mut *place));
            answer = vec![2];
            answer.extend(text.as_bytes());
            answer.extend(place.unwrap_or_default().as_bytes());
            // What is inside can have a `drop` that panics too.
            std::mem::forget(reason);
        }
        if answer.len() > MAX_SIZE {
            let text = "the result does not fit into 256 MB, this is the most that Rust can give";
            answer = vec![2];
            answer.extend(text.as_bytes());
        }
        let _ = std::io::stdout().flush();
        let size = (answer.len() as u64).to_le_bytes();
        // One write is faster for small answers.
        let is_sent = if answer.len() < 4096 {
            socket.write_all(&[&size[..], &answer[..]].concat())
        } else {
            socket.write_all(&size).and_then(|()| socket.write_all(&answer))
        };
        if is_sent.is_err() {
            return;
        }
    }
}

fn next_call(from: &mut UnixStream) -> Option<Vec<u8>> {
    let mut size = [0; 8];
    from.read_exact(&mut size).ok()?;
    let mut call = vec![0; u64::from_le_bytes(size) as usize];
    from.read_exact(&mut call).ok()?;
    Some(call)
}

fn take<const N: usize>(from: &mut &[u8]) -> [u8; N] {
    let (first, rest) = from.split_at(N);
    *from = rest;
    first.try_into().expect("the length is the same")
}

trait Value: Sized {
    fn read(from: &mut &[u8]) -> Self;
    fn write(&self, to: &mut Vec<u8>);
}

impl Value for i64 {
    fn read(from: &mut &[u8]) -> Self {
        Self::from_le_bytes(take(from))
    }

    fn write(&self, to: &mut Vec<u8>) {
        to.extend(self.to_le_bytes());
    }
}

impl Value for f64 {
    fn read(from: &mut &[u8]) -> Self {
        Self::from_le_bytes(take(from))
    }

    fn write(&self, to: &mut Vec<u8>) {
        to.extend(self.to_le_bytes());
    }
}

impl Value for bool {
    fn read(from: &mut &[u8]) -> Self {
        take::<1>(from)[0] == 1
    }

    fn write(&self, to: &mut Vec<u8>) {
        to.push(u8::from(*self));
    }
}

impl Value for () {
    fn read(_: &mut &[u8]) -> Self {}

    fn write(&self, _: &mut Vec<u8>) {}
}

impl Value for String {
    fn read(from: &mut &[u8]) -> Self {
        let size = i64::read(from) as usize;
        let (text, rest) = from.split_at(size);
        *from = rest;
        Self::from_utf8(text.to_vec()).expect("a string in Dzyga is UTF-8")
    }

    fn write(&self, to: &mut Vec<u8>) {
        (self.len() as i64).write(to);
        to.extend(self.as_bytes());
    }
}

impl<T: Value> Value for Vec<T> {
    fn read(from: &mut &[u8]) -> Self {
        let count = i64::read(from);
        (0..count).map(|_| T::read(from)).collect()
    }

    fn write(&self, to: &mut Vec<u8>) {
        (self.len() as i64).write(to);
        self.iter().for_each(|item| item.write(to));
    }
}

impl<T: Value> Value for Option<T> {
    fn read(from: &mut &[u8]) -> Self {
        bool::read(from).then(|| T::read(from))
    }

    fn write(&self, to: &mut Vec<u8>) {
        self.is_some().write(to);
        self.iter().for_each(|item| item.write(to));
    }
}

fn give<T: Value>(value: T, to: &mut Vec<u8>) {
    to.push(0);
    value.write(to);
}

fn give_result<T: Value, E: std::fmt::Display>(result: Result<T, E>, to: &mut Vec<u8>) {
    match result {
        Ok(value) => give(value, to),
        Err(error) => {
            to.push(1);
            to.extend(error.to_string().as_bytes());
        }
    }
}
