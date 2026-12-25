//! Messages on the wire: a header with the length, an empty line and JSON.

use std::io::{self, BufRead, Read, Write};

use super::json::Json;

/// What has come from the editor.
#[derive(Debug, PartialEq)]
pub enum Message {
    Json(Json),
    /// The length was right, but the text is not JSON.
    Broken,
}

/// The next message, `None` at the end of the input. After an error it is not known where the next
/// one starts.
pub fn read(input: &mut dyn BufRead) -> io::Result<Option<Message>> {
    let wrong = |text: &str| io::Error::new(io::ErrorKind::InvalidData, text.to_string());
    let mut length = None;
    let mut is_first = true;
    loop {
        let mut line = Vec::new();
        // A header is short. Without the limit a stream without line breaks would fill the memory.
        if (&mut *input).take(10_000).read_until(b'\n', &mut line)? == 0 {
            return if is_first {
                Ok(None)
            } else {
                Err(wrong("the input ended inside a header"))
            };
        }
        is_first = false;
        let line = String::from_utf8_lossy(&line);
        let line = line.trim();
        if line.is_empty() {
            break;
        }
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| wrong("a header of a message is needed: `Content-Length: 10`"))?;
        if name.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse::<u64>().ok();
        }
    }
    let length = length.ok_or_else(|| wrong("a message has no `Content-Length`"))?;
    let mut text = Vec::new();
    input.take(length).read_to_end(&mut text)?;
    if (text.len() as u64) < length {
        return Err(wrong("the input ended inside a message"));
    }
    let json = String::from_utf8(text).ok();
    let json = json.and_then(|text| Json::parse(&text));
    Ok(Some(json.map_or(Message::Broken, Message::Json)))
}

pub fn write(out: &mut dyn Write, message: &Json) -> io::Result<()> {
    let text = message.to_string();
    write!(out, "Content-Length: {}\r\n\r\n{text}", text.len())?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_messages() {
        let mut out = Vec::new();
        write(&mut out, &Json::from("є")).unwrap();
        out.extend(b"Content-Type: x\r\ncontent-length: 2\r\n\r\n{oContent-Length: 1\n\n1");
        let input = &mut &out[..];
        let mut next = || read(input).unwrap();
        assert_eq!(next(), Some(Message::Json("є".into())));
        assert_eq!(next(), Some(Message::Broken));
        assert_eq!(next(), Some(Message::Json(Json::Number(1.0))));
        assert_eq!(next(), None);
    }

    #[test]
    fn wrong_headers() {
        let texts = [
            "x\r\n\r\n",
            "A: b\r\n\r\n",
            "Content-Length: 5\r\n\r\n1",
            "Content-Length: 5",
        ];
        for text in texts {
            assert!(read(&mut text.as_bytes()).is_err(), "{text}");
        }
    }
}
