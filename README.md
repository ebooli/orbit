# Orbit

A small Windows utility that does two things:

- **Command palette.** Press Alt+Space anywhere and search your apps, chosen folders, recent files, websites and workspaces.
- **Workspaces.** Save which windows are open and where they are, then bring the whole layout back later.

It is one program of about 1 MB. There is no installer, and it needs no other software.

## Using it

Run `orbit.exe`. It lives in the system tray. Settings open the first time.

| Key | In the palette |
| --- | --- |
| Up, Down | Choose a result |
| Enter | Open it, or restore the workspace |
| Ctrl+Enter | Show a file in its folder |
| Ctrl+1 to Ctrl+8 | Open that row directly |
| Tab, Shift+Tab | Switch between all, apps, files, sites and workspaces |
| Esc | Clear the search, then close |

Type `save` and a name to save the current layout. Using the same name again replaces it. Type a web address to open it.

If another program already uses Alt+Space, Orbit picks Ctrl+Shift+Space on first run. You can change the shortcut in settings.

From a terminal or a shortcut: `orbit --restore NAME`, `orbit --save NAME`, `orbit --settings`, `orbit --quit`.

## How restoring works

- Windows that are already open are matched by app, then by window type and title, and moved into place.
- Closed apps are started, with the same document when Orbit could tell what it was. Orbit waits for the real window rather than a splash screen, and checks again after a moment in case the app moves itself.
- Apps that are missing, not responding or running as administrator are listed afterwards. The rest of the layout is still restored.
- Monitors are recognized by their hardware identity. If one is unplugged or has a different size or scale, its windows are resized to fit another monitor and kept on screen.

### Known limits

- Windows does not let a normal program move windows of programs running as administrator.
- Only windows on the current virtual desktop are saved.
- Browser tabs are not saved. The browser's own "continue where you left off" setting covers that.
- Orbit cannot be read by screen readers yet.
- The program is not code-signed, so Windows SmartScreen may warn the first time.

## Your data

Everything is in `%APPDATA%\Orbit` as JSON, and nothing is sent anywhere. Workspaces include window titles and the command lines of saved apps. Command lines that look like they hold a password, a token or a web address are left out. If a file is damaged, Orbit uses the previous copy.

## Building

Install [Rust](https://rustup.rs), then:

```
cargo build --release -p orbit
```

Tests:

```
cargo test -p orbit-core
cargo build -p orbit --examples
cargo test -p orbit -- --test-threads=1
```

The second set opens and moves real windows, so leave the keyboard and mouse alone while it runs, and quit Orbit first.

`core` holds the logic that does not depend on Windows. `app` holds the rest, drawn with Direct2D in software to keep memory use low.

Icons are from [Lucide](https://lucide.dev) (ISC license, in `app/assets/icons/LICENSE`).
