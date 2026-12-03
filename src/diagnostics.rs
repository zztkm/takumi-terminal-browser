use crate::console::Port;
use std::{
    env,
    io::{self, Write},
};

pub fn info() {
    eprintln!("OS={} target=x86_64-pc-windows-msvc", env::consts::OS);
    for (name, port) in [("stdin", Port::stdin()), ("stdout", Port::stdout())] {
        match port {
            Err(e) => eprintln!("{name}: {e}"),
            Ok(p) => eprintln!(
                "{name}: {} {}",
                p.kind(),
                match p.mode() {
                    Ok(m) => format!("console mode=0x{m:04x}"),
                    Err(e) => e.to_string(),
                }
            ),
        }
    }
    for name in [
        "TERM",
        "TERM_PROGRAM",
        "TERM_PROGRAM_VERSION",
        "REX_BLOCK",
        "WT_SESSION",
        "ConEmuANSI",
    ] {
        if let Some(v) = env::var_os(name) {
            eprintln!("{name}={v:?}");
        }
    }
}

pub struct Wire {
    pub port: Port,
    pub trace: bool,
    // Keep stderr out of the middle of multi-chunk transfers even if it is
    // attached to the same terminal. Only retain bounded, escaped previews.
    lines: Vec<String>,
    truncated: bool,
}
impl Wire {
    pub fn new(port: Port, trace: bool) -> Self {
        Self {
            port,
            trace,
            lines: Vec::new(),
            truncated: false,
        }
    }
    pub fn send(&mut self, data: &str) -> io::Result<()> {
        self.port.write(data.as_bytes())?;
        if self.trace {
            let (keys, payload) = data.split_once(';').unwrap_or((data, ""));
            let preview = if data.starts_with("\x1b_G") && payload.len() > 50 {
                format!(
                    "{};{}...<{} bytes>\\x1b\\\\",
                    keys.escape_default(),
                    payload[..32].escape_default(),
                    payload.len() - 34
                )
            } else if data.starts_with("\x1bP") && data.len() > 66 {
                format!(
                    "{}...<{} bytes>\\x1b\\\\",
                    data.as_bytes()[..64].escape_ascii(),
                    data.len() - 66
                )
            } else {
                data.escape_default().to_string()
            };
            self.sample(format!("tx {} bytes: {preview}", data.len()));
        }
        Ok(())
    }
    pub fn sample(&mut self, line: String) {
        if self.lines.len() < 192 {
            self.lines.push(line);
        } else {
            self.truncated = true;
        }
    }
    // Only command-level summaries; their count is fixed by the CLI scenario.
    pub fn note(&mut self, line: String) {
        self.lines.push(line);
    }
}
impl Drop for Wire {
    fn drop(&mut self) {
        let mut err = io::stderr().lock();
        for line in &self.lines {
            let _ = writeln!(err, "{line}");
        }
        if self.truncated {
            let _ = writeln!(err, "trace samples truncated; summaries retained");
        }
    }
}
