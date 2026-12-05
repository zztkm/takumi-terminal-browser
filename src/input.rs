//! A blocking console read belongs to a killable helper, not the deadline-owning
//! thread. A signaled console handle might contain only a resize or key-up.
use crate::console::Port;
use std::{
    env,
    io::{self, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

pub fn helper(events: bool, parent: u32) -> io::Result<()> {
    let port = Port::stdin()?;
    port.mode()?; // never consume arbitrary redirected stdin
    if Port::stdout()?.kind() != "pipe" {
        return Err(io::Error::other("reader needs private parent pipe"));
    }
    // Parent normally kills/reaps this helper immediately. If the parent is
    // forcibly killed, don't leave a blocked reader attached to the console.
    crate::console::watch_parent(parent)?;
    let mut pipe = io::stdout().lock();
    let mut buf = [0; 256];
    loop {
        if events {
            if let Some((unit, count)) = port.event()? {
                // Only ASCII is meaningful to these protocols. Never truncate a
                // non-ASCII code unit into a false ESC. Honor SDK repeat counts.
                let byte = if unit <= 127 { unit as u8 } else { 0xff };
                buf.fill(byte);
                let mut remaining = count as usize;
                while remaining > 0 {
                    let n = remaining.min(buf.len());
                    pipe.write_all(&buf[..n])?;
                    remaining -= n;
                }
            }
        } else {
            let n = port.read(&mut buf)?;
            if n == 0 {
                return Ok(());
            }
            pipe.write_all(&buf[..n])?;
        }
        pipe.flush()?;
    }
}

struct Stop(Child);
impl Drop for Stop {
    fn drop(&mut self) {
        // Only this program's private reader is terminated. It owns no mode guard.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub struct Reader {
    _child: Stop,
    rx: Receiver<io::Result<Vec<u8>>>,
}

pub fn start(
    w: &mut crate::diagnostics::Wire,
    events: bool,
    vt: bool,
) -> io::Result<(impl Drop + use<>, Reader)> {
    let input = Port::stdin()?;
    let old = input.mode()?;
    let guard = crate::console::input_mode(input, vt)?;
    w.note(format!(
        "input={} VT={vt} mode=0x{old:04x}->0x{:04x}",
        if events {
            "events (ASCII projection)"
        } else {
            "ReadFile bytes"
        },
        input.mode()?
    ));
    Ok((guard, Reader::start(events)?))
}

impl Reader {
    pub fn start(events: bool) -> io::Result<Self> {
        let mut child = Stop(
            Command::new(env::current_exe()?)
                .arg(if events { "__read-events" } else { "__read-vt" })
                .arg(std::process::id().to_string())
                .stdin(Stdio::inherit())
                .stdout(Stdio::piped())
                .spawn()?,
        );
        let mut pipe = child.0.stdout.take().unwrap();
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("response pipe".into())
            .spawn(move || {
                let mut buf = [0; 256];
                loop {
                    let msg = match pipe.read(&mut buf) {
                        Ok(0) => Err(io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "reader exited",
                        )),
                        Ok(n) => Ok(buf[..n].to_vec()),
                        Err(e) => Err(e),
                    };
                    let stop = msg.is_err();
                    if tx.send(msg).is_err() || stop {
                        break;
                    }
                }
            })?;
        Ok(Self { _child: child, rx })
    }

    /// One bounded packet; zero timeout polls without blocking.
    pub fn packet(&self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        match self.rx.recv_timeout(timeout) {
            Ok(data) => data.map(Some),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => {
                Err(io::Error::other("reader pipe disconnected"))
            }
        }
    }

    pub fn replies(
        &self,
        w: &mut crate::diagnostics::Wire,
        limit: Duration,
        mut accept: impl FnMut(takumi_terminal_browser::response::Reply) -> bool,
    ) -> io::Result<Outcome> {
        let mut parser = takumi_terminal_browser::response::Parser::default();
        let mut received = 0;
        let start = Instant::now();
        let result = collect(&self.rx, limit, |bytes| {
            received += bytes.len();
            if w.trace {
                w.sample(format!("rx {}: {}", bytes.len(), bytes.escape_ascii()));
            }
            let mut matched = false;
            for &b in bytes {
                if let Some(r) = parser.push(b) {
                    if w.trace {
                        w.sample(format!("parsed: {r:?}"));
                    }
                    matched |= accept(r);
                }
            }
            matched
        })?;
        w.note(format!(
            "wait: {result:?} elapsed={}ms budget={}ms rx={} pending={}",
            start.elapsed().as_millis(),
            limit.as_millis(),
            received,
            parser.pending_len()
        ));
        Ok(result)
    }
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Matched,
    Timeout,
    InputLimit,
}
fn collect(
    rx: &Receiver<io::Result<Vec<u8>>>,
    limit: Duration,
    mut on_data: impl FnMut(&[u8]) -> bool,
) -> io::Result<Outcome> {
    let end = Instant::now() + limit;
    let mut total = 0;
    loop {
        let now = Instant::now();
        if now >= end {
            return Ok(Outcome::Timeout);
        }
        match rx.recv_timeout(end - now) {
            Ok(msg) => {
                let data = msg?;
                total += data.len();
                if on_data(&data) {
                    return Ok(Outcome::Matched);
                }
                if total >= 16384 {
                    return Ok(Outcome::InputLimit);
                }
            }
            Err(RecvTimeoutError::Timeout) => return Ok(Outcome::Timeout),
            Err(RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other("reader pipe disconnected"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_read_then_deadline() {
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(b"\x1b_Gi=1".to_vec())).unwrap();
        let mut p = takumi_terminal_browser::response::Parser::default();
        assert_eq!(
            collect(&rx, Duration::from_millis(50), |b| b
                .iter()
                .any(|&c| p.push(c).is_some()))
            .unwrap(),
            Outcome::Timeout
        );
        assert_eq!(p.pending_len(), 6);
    }
    #[test]
    fn bounded_noise() {
        let (tx, rx) = mpsc::channel();
        for _ in 0..64 {
            tx.send(Ok(vec![b'k'; 256])).unwrap();
        }
        assert_eq!(
            collect(&rx, Duration::from_secs(2), |_| false).unwrap(),
            Outcome::InputLimit
        );
    }
}
