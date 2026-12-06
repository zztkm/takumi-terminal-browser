use std::{
    env,
    ffi::OsString,
    fs::{File, OpenOptions},
    io,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const USAGE: &str = "usage: ttb self update [--check]";
pub(crate) const LOCK_FILE: &str = "ttb.exe.update.lock";

// Only embedded code goes on the PowerShell command line. Paths (including
// spaces, apostrophes and other PowerShell metacharacters) are environment data.
const SCRIPT: &str = concat!(
    "$encoding = [Console]::OutputEncoding; try { & {\n",
    include_str!("self-update.ps1"),
    "\n} $env:TTB_UPDATE_EXE $env:TTB_UPDATE_VERSION ($env:TTB_UPDATE_CHECK -eq '1')",
    "\n} catch { [Console]::Error.WriteLine(('ttb: self update: {0}' -f $_.Exception.Message)); exit 1 }",
    " finally { [Console]::OutputEncoding = $encoding }",
);

fn system_directory() -> io::Result<PathBuf> {
    let mut buffer = vec![0; 260];
    loop {
        // The buffer is writable for the stated number of UTF-16 code units.
        let len =
            unsafe { crate::ffi::GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        let len = len as usize;
        if len < buffer.len() {
            return Ok(PathBuf::from(OsString::from_wide(&buffer[..len])));
        }
        buffer.resize(len, 0);
    }
}

pub(crate) fn cli(mut args: impl Iterator<Item = String>) -> io::Result<u8> {
    if args.next().as_deref() != Some("update") {
        return Err(crate::invalid(USAGE));
    }
    let check = match (args.next().as_deref(), args.next()) {
        (None, None) => false,
        (Some("--check"), None) => true,
        (Some("--help"), None) => {
            println!("{USAGE}");
            return Ok(0);
        }
        _ => return Err(crate::invalid(USAGE)),
    };
    let home = system_directory()?.join(r"WindowsPowerShell\v1.0");
    let status = Command::new(home.join("powershell.exe"))
        .current_dir(&home)
        .env("PSModulePath", home.join("Modules"))
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            SCRIPT,
        ])
        .env("TTB_UPDATE_EXE", env::current_exe()?)
        .env("TTB_UPDATE_VERSION", env!("CARGO_PKG_VERSION"))
        .env("TTB_UPDATE_CHECK", if check { "1" } else { "0" })
        .stdin(Stdio::null())
        .status()?;
    Ok(if status.success() { 0 } else { 1 })
}

pub(crate) fn open_browser_host(path: &Path) -> io::Result<File> {
    let lock = path.with_file_name(LOCK_FILE);
    let check = || {
        if lock.try_exists()? {
            return Err(io::Error::other(
                "TTB is updating; try again after it finishes",
            ));
        }
        Ok(())
    };
    check()?;
    // The updater replaces the host first. Deny write/delete sharing while
    // browsing. After opening, recheck in case the updater just acquired its lock.
    let file = OpenOptions::new().read(true).share_mode(1).open(path)?;
    check()?;
    Ok(file)
}
