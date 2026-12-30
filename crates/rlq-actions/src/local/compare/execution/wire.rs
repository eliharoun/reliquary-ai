//! One outstanding request. Only bounded UTF-8 text, timing and an optional
//! memory observation cross this channel after the signed worker handshake.
use super::*;
use std::io::{ErrorKind, Read, Write};

pub(super) struct Wire(UnixStream);
impl Wire {
    pub(super) fn new(socket: UnixStream) -> Result<Self> {
        socket
            .set_nonblocking(true)
            .map_err(|_| Fault::Restricted)?;
        Ok(Self(socket))
    }
    fn transfer(
        &self,
        mut data: &mut [u8],
        send: bool,
        timeout: Duration,
        live: &mut dyn FnMut() -> bool,
    ) -> Result<()> {
        let started = Instant::now();
        let mut stream = &self.0;
        while !data.is_empty() {
            if !live() {
                return Err(Fault::Cancelled);
            }
            if started.elapsed() >= timeout {
                return Err(Fault::Restricted);
            }
            match if send {
                stream.write(data)
            } else {
                stream.read(data)
            } {
                Ok(0) => return Err(Fault::Restricted),
                Ok(n) => data = data.get_mut(n..).ok_or(Fault::Restricted)?,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(_) => return Err(Fault::Restricted),
            }
        }
        Ok(())
    }
    pub(super) fn send(&self, data: &[u8], live: &mut dyn FnMut() -> bool) -> Result<()> {
        self.transfer(&mut data.to_vec(), true, Duration::from_secs(330), live)
    }
    pub(super) fn ready(&self, live: &mut dyn FnMut() -> bool) -> Result<[u8; 64]> {
        // Budget for independent media verification, staging and the engine's
        // ten-minute loading deadline. The worker checks expiry before spawn.
        let mut proof = [0; 64];
        self.transfer(&mut proof, false, Duration::from_secs(1800), live)?;
        Ok(proof)
    }
    pub(super) fn read<const N: usize>(&self, live: &mut dyn FnMut() -> bool) -> Result<[u8; N]> {
        let mut bytes = [0; N];
        self.transfer(&mut bytes, false, Duration::from_secs(330), live)?;
        Ok(bytes)
    }
    fn text(&self, limit: usize, live: &mut dyn FnMut() -> bool) -> Result<String> {
        let len = u32::from_be_bytes(self.read(live)?) as usize;
        if !(1..=limit).contains(&len) {
            return Err(Fault::Restricted);
        }
        let mut value = vec![0; len];
        self.transfer(&mut value, false, Duration::from_secs(330), live)?;
        String::from_utf8(value).map_err(|_| Fault::Restricted)
    }
    pub(super) fn turn(
        &self,
        index: u32,
        prompt: &str,
        live: &mut dyn FnMut() -> bool,
    ) -> Result<Measurement> {
        if prompt.is_empty() || prompt.len() > 8192 {
            return Err(Fault::Invalid);
        }
        self.send(&index.to_be_bytes(), live)?;
        self.send(&(prompt.len() as u32).to_be_bytes(), live)?;
        self.send(prompt.as_bytes(), live)?;
        if u32::from_be_bytes(self.read(live)?) != index {
            return Err(Fault::Restricted);
        }
        let first_visible_ms = u64::from_be_bytes(self.read(live)?);
        let tokens_per_second = f64::from_be_bytes(self.read(live)?);
        if !tokens_per_second.is_finite() || tokens_per_second < 0.0 {
            return Err(Fault::Restricted);
        }
        // Both tags differ from the leading zero of a legacy response length.
        let peak_bytes = match self.read::<1>(live)? {
            [b'-'] => None,
            [b'+'] => {
                let peak = u64::from_be_bytes(self.read(live)?);
                if peak == 0 {
                    return Err(Fault::Restricted);
                }
                Some(peak)
            }
            _ => return Err(Fault::Restricted),
        };
        Ok(Measurement {
            text: self.text(Comparison::RESPONSE_BYTES, live)?,
            first_visible_ms,
            tokens_per_second,
            peak_bytes,
        })
    }
    pub(super) fn prompt(
        &self,
        index: u32,
        hash: &str,
        live: &mut dyn FnMut() -> bool,
    ) -> Result<String> {
        if u32::from_be_bytes(self.read(live)?) != index {
            return Err(Fault::Restricted);
        }
        let prompt = self.text(8192, live)?;
        if prompt.trim().is_empty() || records::digest(prompt.as_bytes()) != hash {
            return Err(Fault::Changed);
        }
        Ok(prompt)
    }
    pub(super) fn reply(
        &self,
        index: u32,
        m: Measurement,
        live: &mut dyn FnMut() -> bool,
    ) -> Result<()> {
        if !(1..=Comparison::RESPONSE_BYTES).contains(&m.text.len())
            || !m.tokens_per_second.is_finite()
            || m.tokens_per_second < 0.0
            || m.peak_bytes == Some(0)
        {
            return Err(Fault::Restricted);
        }
        self.send(&index.to_be_bytes(), live)?;
        self.send(&m.first_visible_ms.to_be_bytes(), live)?;
        self.send(&m.tokens_per_second.to_be_bytes(), live)?;
        if let Some(peak) = m.peak_bytes {
            self.send(b"+", live)?;
            self.send(&peak.to_be_bytes(), live)?;
        } else {
            self.send(b"-", live)?;
        }
        self.send(&(m.text.len() as u32).to_be_bytes(), live)?;
        self.send(m.text.as_bytes(), live)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pair() -> Result<(Wire, Wire)> {
        let (a, b) = UnixStream::pair().map_err(|_| Fault::Storage)?;
        Ok((Wire::new(a)?, Wire::new(b)?))
    }
    #[test]
    fn ordered_turns() -> Result<()> {
        let (parent, worker) = pair()?;
        assert!(matches!(parent.ready(&mut || false), Err(Fault::Cancelled)));
        worker.send(&[b'a'; 64], &mut || true)?;
        assert_eq!(parent.ready(&mut || true)?, [b'a'; 64]);
        let prompts = ["one", "one", "二", "二"];
        std::thread::scope(|scope| -> Result<()> {
            let child = scope.spawn(move || -> Result<()> {
                for (i, p) in prompts.iter().enumerate() {
                    let text =
                        worker.prompt(i as u32, &records::digest(p.as_bytes()), &mut || true)?;
                    worker.reply(
                        i as u32,
                        Measurement {
                            text,
                            first_visible_ms: 42,
                            tokens_per_second: 2.5,
                            peak_bytes: (i % 2 == 1).then_some(6_442_450_944),
                        },
                        &mut || true,
                    )?;
                }
                Ok(())
            });
            for (i, p) in prompts.iter().enumerate() {
                let m = parent.turn(i as u32, p, &mut || true)?;
                assert_eq!(m.text, *p);
                assert_eq!(m.first_visible_ms, 42);
                assert_eq!(m.tokens_per_second, 2.5);
                assert_eq!(m.peak_bytes, (i % 2 == 1).then_some(6_442_450_944));
            }
            child.join().map_err(|_| Fault::Restricted)?
        })
    }
    #[test]
    fn rejects_legacy_and_invalid_peak_frames() -> Result<()> {
        let (_, writer) = pair()?;
        let invalid = Measurement {
            text: "fixture".into(),
            first_visible_ms: 1,
            tokens_per_second: 1.0,
            peak_bytes: Some(0),
        };
        assert!(matches!(
            writer.reply(0, invalid, &mut || false),
            Err(Fault::Restricted)
        ));
        for bytes in [&b""[..], b"?", b"+", b"+\0\0\0\0\0\0\0\0"] {
            let (parent, worker) = pair()?;
            worker.send(&[0; 20], &mut || true)?;
            worker.send(bytes, &mut || true)?;
            worker.send(b"\0\0\0\x01x", &mut || true)?;
            worker
                .0
                .shutdown(std::net::Shutdown::Write)
                .map_err(|_| Fault::Storage)?;
            assert!(matches!(
                parent.turn(0, "test", &mut || true),
                Err(Fault::Restricted)
            ));
        }
        Ok(())
    }
    #[test]
    fn rejects_unapproved_turns_and_partial_replies() -> Result<()> {
        for data in [
            &b"\0\0\0\x01"[..],
            b"\0\0\0\0\0\0\x20\x01",
            b"\0\0\0\0\0\0\0\x01x",
        ] {
            let (a, b) = pair()?;
            a.send(data, &mut || true)?;
            drop(a);
            assert!(b.prompt(0, &records::digest(b"y"), &mut || true).is_err());
        }
        let (a, b) = pair()?;
        assert!(matches!(
            a.turn(0, "abc", &mut || false),
            Err(Fault::Cancelled)
        ));
        b.send(&[0; 8], &mut || true)?;
        b.0.shutdown(std::net::Shutdown::Write)
            .map_err(|_| Fault::Storage)?;
        assert!(a.turn(0, "abc", &mut || true).is_err());
        Ok(())
    }
}
