# Takumi Terminal Browser (TTB)

[日本語](README.ja.md)

TTB is an experimental browser for Windows that displays web pages in a terminal pane. It has been tested with Rex and Windows Terminal. WebView2 renders the page, and the Rust CLI sends it to the terminal as an image. You can click links, scroll, and type into basic forms without opening a separate browser window.

![TTB displaying its home page in Windows Terminal](docs/images/browser-windows-terminal-sixel.png)

## Getting started

On Windows 11 x64, download `ttb-windows-x64.zip` from the **Assets** section of [GitHub Releases](https://github.com/zztkm/takumi-terminal-browser/releases) and extract the entire archive. Make sure the [Microsoft Edge WebView2 Evergreen Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) is installed. The ZIP does not require Rust or a separate SDK installation.

Open Rex or Windows Terminal, change to the extracted folder, and run:

```powershell
.\ttb.exe browse                   # Rex (Kitty Graphics, the default)
.\ttb.exe browse --graphics sixel  # Windows Terminal (experimental)
```

TTB doesn't detect your terminal automatically. Append an HTTP or HTTPS URL to open it; otherwise TTB opens the bundled offline home page. Press `Ctrl+C` to quit. Run `ttb browse --help` for options.

TTB is not a general-purpose browser. It does not support IME input, authentication, or downloads, and it does not isolate network access.

## More information

- [Controls and terminal compatibility (Japanese)](docs/browser.md)
- [Building from source (Japanese)](docs/build.md)
- [Contributing and testing (Japanese)](CONTRIBUTING.md) · [Rust verification report (Japanese)](docs/rust-verification.md)

[MIT License](LICENSE) · [Third-party software (Japanese)](THIRD_PARTY.md)
