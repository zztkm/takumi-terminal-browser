# Takumi Terminal Browser (TTB)

[日本語](README.ja.md)

TTB is an experimental browser that displays web pages in a Windows terminal pane. WebView2 renders the page, and the Rust CLI sends it to the terminal as an image. You can click links, scroll, and type into basic forms without opening a separate browser window.

![TTB displaying its home page in Windows Terminal](docs/images/browser-windows-terminal-sixel.png)

## Getting started

You'll need Windows 11 x64, Rust with the MSVC toolchain, and the WebView2 SDK and Runtime. Follow the [build instructions (Japanese)](docs/build.md), then run one of these commands from the repository root:

```powershell
.\target\release\ttb.exe browse                   # Rex (Kitty Graphics, the default)
.\target\release\ttb.exe browse --graphics sixel  # Windows Terminal (experimental)
```

TTB doesn't detect your terminal automatically. Append an HTTP or HTTPS URL to open it; otherwise TTB opens the bundled offline home page. Press `Ctrl+C` to quit. Run `ttb browse --help` for options.

TTB is not a general-purpose browser. It does not support IME input, authentication, or downloads, and it does not isolate network access.

## More information

- [Controls and terminal compatibility (Japanese)](docs/browser.md)
- [Contributing and testing (Japanese)](CONTRIBUTING.md) · [Rust verification report (Japanese)](docs/rust-verification.md)

[MIT License](LICENSE) · [Third-party software (Japanese)](THIRD_PARTY.md)
