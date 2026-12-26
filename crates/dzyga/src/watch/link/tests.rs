use dzyga_macro::Files;
use dzyga_syntax::Sources;

use super::*;

fn bundle() -> Bundle {
    let texts = [("a.txt", Ok("text")), ("b.txt", Err("no such file"))];
    let own = |text: Result<&str, &str>| text.map(String::from).map_err(String::from);
    let texts = texts.into_iter();
    let texts = texts.map(|(path, text)| ((None, path.to_string()), own(text)));
    let mut sources = Sources::one("Spinfile", "dzyga \"0.1\"\n");
    sources.add("a.dzg", "");
    sources.add("b.dzg", "puts \"привіт\"\n");
    let project = Project {
        sources,
        code: 1,
        files: Files::ready(texts.collect()),
        folder: None,
        spins: Vec::new(),
        crates: Vec::new(),
        unknown: Vec::new(),
    };
    Bundle::new(&project, 1)
}

#[test]
fn bundle_goes_through_bytes() {
    let bytes = bundle().write(7);
    assert_eq!(Bundle::read(&mut &bytes[..]).unwrap(), (7, bundle()));
    for len in 0..bytes.len() {
        assert!(Bundle::read(&mut &bytes[..len]).is_err(), "{len}");
    }
}

#[test]
fn bundle_gives_the_same_project() {
    let (project, main) = bundle().project().unwrap();
    assert_eq!(Bundle::new(&project, main), bundle());
}

#[test]
fn answers_go_through_bytes() {
    for answer in [Answer::Got(1), Answer::Done(2), Answer::Refused(3)] {
        let mut bytes = Vec::new();
        answer.write(&mut bytes).unwrap();
        assert_eq!(Answer::read(&mut &bytes[..]).unwrap(), answer);
    }
}

#[cfg(unix)]
#[test]
fn version_comes_to_the_program() {
    let mut link = Link::new().unwrap();
    let desk = Desk::open(&link.path()).unwrap();
    let mut others = Vec::new();
    assert!(link.send(1, &bundle(), &mut || true, &mut |answer| {
        others.push(answer)
    }));
    // The next one stands instead of it.
    desk.answer(Answer::Done(0));
    assert!(
        link.send(2, &Bundle::default(), &mut || true, &mut |answer| others
            .push(answer))
    );
    assert_eq!(others, [Answer::Done(0)]);
    assert_eq!(desk.take(), Some((2, Bundle::default())));
    assert_eq!(desk.take(), None);
    desk.answer(Answer::Done(2));
    assert!(!link.path().exists());
}

#[cfg(unix)]
#[test]
fn nobody_comes() {
    let mut link = Link::new().unwrap();
    let path = link.path();
    assert!(!link.send(1, &bundle(), &mut || false, &mut |_| ()));
    drop(link);
    assert!(!path.exists());
}

/// The path is too long for a socket: the folder does not stay.
#[cfg(unix)]
#[test]
fn folder_without_a_socket() {
    let name = format!("dzyga-link-{}-{}", std::process::id(), "t".repeat(120));
    let temp = std::env::temp_dir().join(name);
    std::fs::create_dir(&temp).unwrap();
    assert!(Link::new_in(&temp).is_err());
    let left = std::fs::read_dir(&temp).unwrap().count();
    std::fs::remove_dir_all(&temp).unwrap();
    assert_eq!(left, 0);
}
