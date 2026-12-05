use crate::{Options, Wire, fresh_id, input, pattern};
use std::{io, num::NonZeroU32 as Id, thread};
use takumi_terminal_browser::{
    graphics::{self, Pixels, Placement, Replies},
    response::Reply,
    sixel,
};

// Silence is useful for visual checks; opt-in acknowledgements test the store
// independently of the client's renderer. Delete itself has no required ACK.
fn command(
    w: &mut Wire,
    o: &Options,
    id: Id,
    placement: Option<Id>,
    exists: bool,
    send: impl FnOnce(&mut Wire, Replies) -> io::Result<()>,
) -> io::Result<()> {
    if !o.ack {
        return send(w, Replies::Quiet);
    }
    w.port.mode()?;
    let (_mode, reader) = input::start(w, o.events, o.vt)?;
    send(w, Replies::Request)?;
    let mut answer = None;
    let outcome = reader.replies(w, o.deadline, |r| {
        if let Reply::Graphics {
            image,
            placement: p,
            frame: None,
            message,
        } = r
            && image == id
            && p == placement
        {
            answer = Some(message);
        }
        answer.is_some()
    })?;
    let message = answer.ok_or_else(|| {
        io::Error::new(
            if outcome == input::Outcome::InputLimit {
                io::ErrorKind::InvalidData
            } else {
                io::ErrorKind::TimedOut
            },
            format!("{outcome:?}: no matching graphics acknowledgement (rendering unknown)"),
        )
    })?;
    w.note(format!("ack i={id} p={placement:?}: {message}"));
    if (exists && message == "OK") || (!exists && message.split(':').next() == Some("ENOENT")) {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "unexpected graphics reply: {message}"
        )))
    }
}

pub fn draw(w: &mut Wire, o: &Options) -> io::Result<()> {
    if o.command == "sixel" {
        if o.ack {
            return Err(crate::invalid("Sixel has no per-image acknowledgement"));
        }
        let data = sixel::encode(80, 48, &pattern::gradient(80, 48, false, false))?;
        w.send(&data)?;
        w.send("\r\n")?;
        w.note(format!("sent Sixel 80x48 wire={} bytes", data.len()));
        return Ok(());
    }
    let id = fresh_id();
    let p = Placement {
        id: Id::MIN,
        columns: Id::new(o.cells.0).unwrap(),
        rows: Id::new(o.cells.1).unwrap(),
    };
    let pause = || thread::sleep(o.pause);
    // Reserve rows and return to the start; C=1 keeps puts/updates at that anchor.
    let rows = p.rows.get();
    w.send(&format!("{}\x1b[{rows}A\r", "\r\n".repeat(rows as usize)))?;
    let show = |w: &mut Wire, kind: &str, swap: bool, place: Option<Placement>| -> io::Result<()> {
        let (width, height) = if kind == "chunked" {
            (128, 96)
        } else {
            (24, 16)
        };
        let data;
        let (pixels, len) = if kind == "png" {
            (Pixels::Png(pattern::PNG), pattern::PNG.len())
        } else {
            let alpha = kind == "rgba";
            data = pattern::gradient(width, height, alpha, swap);
            (
                if alpha {
                    Pixels::Rgba(width.into(), height.into(), &data)
                } else {
                    Pixels::Rgb(width.into(), height.into(), &data)
                },
                data.len(),
            )
        };
        let mut n = 0;
        command(w, o, id, place.map(|p| p.id), true, |w, replies| {
            n = graphics::transfer(pixels, id, place, replies, |s| w.send(s))?;
            Ok(())
        })?;
        w.note(format!(
            "sent {kind} i={id} raw/file={len} bytes base64={} bytes chunks={n}",
            len.div_ceil(3) * 4
        ));
        Ok(())
    };
    let put = |w: &mut Wire, exists| {
        command(w, o, id, Some(p.id), exists, |w, replies| {
            w.send(&graphics::put(id, p, replies))
        })
    };
    let cmd = o.command.as_str();
    match cmd {
        "rgb" | "rgba" | "png" | "chunked" => show(w, cmd, false, Some(p))?,
        "placement" => {
            show(w, "rgb", false, None)?;
            put(w, true)?;
            pause();
            w.send("\x1b[5C")?;
            put(w, true)?;
        }
        "update" => {
            show(w, "rgb", false, Some(p))?;
            pause();
            show(w, "rgb", true, Some(p))?;
        }
        "delete" => {
            show(w, "rgb", false, Some(p))?;
            pause();
            w.send(&graphics::delete(id, Some(p.id)))?;
            pause();
            put(w, true)?;
            pause();
            w.send(&graphics::delete(id, None))?;
            if o.ack {
                put(w, false)?;
            }
        }
        "demo" => {
            for kind in ["rgb", "rgba", "png", "chunked"] {
                show(w, kind, false, Some(p))?;
                pause();
            }
            w.send("\x1b[5C")?;
            put(w, true)?;
            pause();
            w.send(&graphics::delete(id, None))?;
        }
        _ => unreachable!(),
    }
    w.send(&format!("\r\x1b[{rows}B"))
}
