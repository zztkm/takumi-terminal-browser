# Takumi Terminal Browser (TTB)

[日本語](README.ja.md)

TTB is an experimental browser for Windows that displays web pages in a terminal pane. It has been tested with Rex and Windows Terminal. WebView2 renders the page, and the Rust CLI sends it to the terminal as an image. You can click links, scroll, and type into basic forms without opening a separate browser window.

![TTB displaying its home page in Windows Terminal](docs/images/browser-windows-terminal-sixel.png)

## Getting started

On Windows 11 x64, download `ttb-windows-x64.zip` from the **Assets** section of [GitHub Releases](https://github.com/zztkm/takumi-terminal-browser/releases). Extract the entire archive to a dedicated folder and add the folder containing `ttb.exe` to your user `PATH`. Make sure the [Microsoft Edge WebView2 Evergreen Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) is installed. You don't need Rust or a separate SDK installation.

Restart Rex or Windows Terminal after changing `PATH`, then run TTB from any directory:

```powershell
ttb browse                   # Rex (Kitty Graphics, the default)
ttb browse --graphics sixel  # Windows Terminal (experimental)
```

TTB doesn't detect your terminal automatically. Append an HTTP(S) or local `file:///C:/path/to/index.html` URL; otherwise TTB opens the bundled offline home page. Click the address bar (or press `Ctrl+L`, `Alt+D`, or `F6`) to replace the current URL. Click **↻** to reload the page or **+** to open another browser tab in the same pane. Click a tab label to switch and **×** to close the active tab. Keyboard equivalents are `Ctrl+T`, `Ctrl+(Shift+)Tab`, and `Ctrl+W`. Use `Alt+Left` / `Alt+Right` to go back / forward, and `F5` or `Ctrl+r` to reload. Press `Ctrl+C` to quit. Run `ttb browse --help` for options.

For local HTML, use a drive-letter `file:` URL and percent-encode spaces and non-ASCII characters. UNC URLs, directory browsing, and navigation from a web page to a local file are not supported.

TTB is not a general-purpose browser. It does not support IME input, authentication, or downloads, and it does not isolate network access.

## Updating

For an installation from GitHub Releases, close any running TTB browser sessions and run:

```powershell
ttb self update --check
ttb self update
ttb --version
```

`--check` reports available updates without downloading the ZIP or changing files. Stable builds only consider stable releases; development builds also consider prereleases. TTB does not check for updates during normal startup.

Older builds cannot detect release tags without a leading `v`. When moving from a `v`-tagged build to the new tag format, install the new release ZIP manually once. The new updater recognizes both formats.

Updating requires internet access and write permission in the installation folder. TTB verifies the ZIP's SHA-256 digest from GitHub and the version of the new executable before replacing the CLI, WebView2 host, SDK DLLs, and bundled documentation. To roll back, close TTB and restore the files together from the backup folder printed by the updater.

## More information

- [Controls and terminal compatibility (Japanese)](docs/browser.md)
- [Building from source (Japanese)](docs/build.md)
- [Contributing and testing (Japanese)](CONTRIBUTING.md) · [Rust verification report (Japanese)](docs/rust-verification.md)

[MIT License](LICENSE) · [Third-party software (Japanese)](THIRD_PARTY.md)
