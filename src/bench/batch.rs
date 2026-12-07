//! Coalesce complete Kitty APCs for the console transport; the wire is unchanged.
use std::io;

pub(super) const MAX_APCS: usize = 16;

pub(super) struct ApcBatch<W> {
    limit: usize,
    pending: usize,
    buf: Vec<u8>,
    write: W,
}

impl<W: FnMut(&[u8]) -> io::Result<()>> ApcBatch<W> {
    pub(super) fn new(limit: usize, write: W) -> Self {
        debug_assert!((1..=MAX_APCS).contains(&limit));
        Self {
            limit,
            pending: 0,
            buf: Vec::new(),
            write,
        }
    }

    pub(super) fn push(&mut self, apc: &str) -> io::Result<()> {
        if self.limit == 1 {
            return (self.write)(apc.as_bytes()); // Current path: no buffering or copying.
        }
        self.buf.extend_from_slice(apc.as_bytes());
        self.pending += 1;
        if self.pending == self.limit {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        (self.write)(&self.buf)?;
        self.pending = 0;
        self.buf.clear();
        Ok(())
    }

    // Flush only after successful encoding, never from Drop after an I/O error.
    pub(super) fn finish(mut self) -> io::Result<()> {
        if self.pending > 0 {
            self.flush()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, num::NonZeroU32 as Id};
    use takumi_terminal_browser::graphics::{self, Pixels, Placement, Replies};

    #[test]
    fn only_write_boundaries_change() {
        let pixels = vec![197; 128 * 128 * 4]; // 22 APCs, including a final partial batch.
        let emit = |send: &mut dyn FnMut(&str) -> io::Result<()>| {
            graphics::transfer(
                Pixels::Rgba(128, 128, &pixels),
                Id::MIN,
                Some(Placement {
                    id: Id::MIN,
                    columns: Id::MIN,
                    rows: Id::MIN,
                }),
                Replies::Request,
                send,
            )
            .unwrap()
        };
        let mut reference = Vec::new();
        let chunks = emit(&mut |apc| {
            reference.push(apc.as_bytes().to_vec());
            Ok(())
        });
        for n in [1, 4, 8, MAX_APCS] {
            let mut observed = Vec::new();
            let mut batch = ApcBatch::new(n, |bytes: &[u8]| {
                observed.push(bytes.to_vec());
                Ok(())
            });
            assert_eq!(emit(&mut |apc| batch.push(apc)), chunks);
            batch.finish().unwrap();
            let expected: Vec<_> = reference.chunks(n).map(|group| group.concat()).collect();
            assert_eq!(observed, expected);
            assert_eq!(observed.len(), chunks.div_ceil(n));
        }
    }

    #[test]
    fn drop_does_not_write_after_a_failed_batch() {
        let calls = Cell::new(0);
        {
            let mut batch = ApcBatch::new(2, |_: &[u8]| {
                calls.set(calls.get() + 1);
                Err(io::Error::from(io::ErrorKind::BrokenPipe))
            });
            batch.push("first APC").unwrap();
            assert_eq!(calls.get(), 0);
            assert_eq!(
                batch.push("second APC").unwrap_err().kind(),
                io::ErrorKind::BrokenPipe
            );
        }
        assert_eq!(calls.get(), 1);
    }
}
