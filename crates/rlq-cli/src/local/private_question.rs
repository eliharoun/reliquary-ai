//! Keep interactive provider questions out of argv and shell history.
//! Read the terminal directly so a paste cannot prefill the buffered approval.
use super::*;
use rustix::termios::{
    LocalModes, OptionalActions, QueueSelector, SpecialCodeIndex, Termios, tcflush, tcgetattr,
    tcsetattr,
};

pub(super) fn discard_pending() -> Result<()> {
    tcflush(io::stdin(), QueueSelector::IFlush).map_err(|_| Fault::Restricted)
}

struct Restore {
    original: Termios,
    active: bool,
}

impl Drop for Restore {
    fn drop(&mut self) {
        if self.active {
            let _ = tcsetattr(io::stdin(), OptionalActions::Flush, &self.original);
        }
    }
}

pub(super) fn read() -> Result<String> {
    let stdin = io::stdin();
    let original = tcgetattr(&stdin).map_err(|_| Fault::Restricted)?;
    let mut hidden = original.clone();
    hidden.make_raw();
    // Retain normal newline handling for the localized terminal prompt.
    hidden.output_modes = original.output_modes;
    hidden.special_codes[SpecialCodeIndex::VMIN] = 1;
    hidden.special_codes[SpecialCodeIndex::VTIME] = 0;
    let mut restore = Restore {
        original,
        active: true,
    };
    tcsetattr(&stdin, OptionalActions::Flush, &hidden).map_err(|_| Fault::Restricted)?;
    let active = tcgetattr(&stdin).map_err(|_| Fault::Restricted)?;
    if active
        .local_modes
        .intersects(LocalModes::ECHO | LocalModes::ECHONL | LocalModes::ICANON | LocalModes::ISIG)
    {
        return Err(Fault::Restricted);
    }
    emit(true, &t("provider-ask-hidden"))?;
    let result = question(|| {
        let mut byte = [0u8];
        match rustix::io::read(&stdin, &mut byte) {
            Ok(1) => Ok(byte[0]),
            _ => Err(Fault::Cancelled),
        }
    });
    // Require successful restoration before allowing the review to proceed.
    // The drop guard retries on failure and also handles early returns.
    tcsetattr(&stdin, OptionalActions::Flush, &restore.original).map_err(|_| Fault::Restricted)?;
    restore.active = false;
    result
}

fn question(mut next: impl FnMut() -> Result<u8>) -> Result<String> {
    let mut bytes = Vec::new();
    loop {
        match next()? {
            b'\n' | b'\r' => break,
            3 | 4 => return Err(Fault::Cancelled),
            8 | 127 => {
                // Remove one complete UTF-8 code point, never a partial byte.
                let mut line = String::from_utf8(bytes).map_err(|_| Fault::Invalid)?;
                line.pop();
                bytes = line.into_bytes();
            }
            byte if byte.is_ascii_control() => return Err(Fault::Invalid),
            byte if bytes.len() < 8000 => bytes.push(byte),
            _ => return Err(Fault::Invalid),
        }
    }
    let line = String::from_utf8(bytes).map_err(|_| Fault::Invalid)?;
    if line.trim().is_empty() {
        return Err(Fault::Cancelled);
    }
    if clean_field(&line) != line {
        return Err(Fault::Invalid);
    }
    Ok(line)
}

#[test]
fn bounded_hidden_question() -> Result<()> {
    fn parse(input: &[u8]) -> Result<String> {
        let mut bytes = input.iter().copied();
        question(|| bytes.next().ok_or(Fault::Cancelled))
    }
    let max = "🦀".repeat(2000);
    assert_eq!(parse(format!("{max}\r").as_bytes())?, max);
    assert_eq!(parse("a🦀\x7fb\nASK".as_bytes())?, "ab");
    for input in [b"\x03".as_slice(), b" \r", b"x\x04", b"unfinished"] {
        assert_eq!(parse(input), Err(Fault::Cancelled));
    }
    for bad in [
        "x\u{202e}\n",
        "bad\x1b\n",
        &format!("{max}x\n"),
        &format!("{}\n", "x".repeat(2001)),
    ] {
        assert_eq!(parse(bad.as_bytes()), Err(Fault::Invalid));
    }
    assert_eq!(parse(b"\xff\n"), Err(Fault::Invalid));
    Ok(())
}
