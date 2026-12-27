# Orbit

A small Windows utility that searches your PC and looks after your windows:

- **Command palette.** Press Alt+Space anywhere and search your apps, chosen folders, recent files, websites and workspaces.
- **Workspaces.** Save which windows are open and where they are, then bring the whole layout back later.
- **Projects.** A workspace can also open files, folders and websites, and switch the wallpaper, accent color and sound output.
- **Routines.** Show Orbit something once, such as opening your morning apps and placing them, then run it by name.
- **Shared setups.** Save a workspace as a small file. On another PC, Orbit rebuilds it with the apps that are there.
- **Time machine.** Orbit remembers how your windows were arranged for 7 days. Scrub back to any moment, or type a time such as `3pm` or `20 min ago` in the palette. After a restart it offers the layout from before.
- **Triggers.** Restore a workspace by itself when an app opens or the number of monitors changes, and put everything back when the app closes.
- **AI helper.** Off until you turn it on. Ask for things in your own words, such as "put my browser on the left and my notes on the right". Orbit shows each step first, and nothing happens until you agree.
- **Themes.** Classic, glass, soft and liquid glass, each dark or light, with your own accent color, roundness, size, spacing and speed.

It is one program of less than 2 MB. There is no installer, and it needs no other software.

## Using it

Run `orbit.exe` to open Orbit's window. Closing it leaves Orbit in the system tray, and running it again brings the window back.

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

From a terminal or a shortcut: `orbit --restore NAME`, `orbit --save NAME`, `orbit --undo`, `orbit --palette`, `orbit --quit`.

## How restoring works

- Windows that are already open are matched by app, then by window type and title, and moved into place.
- Closed apps are started, with the same document when Orbit could tell what it was. Orbit waits for the real window rather than a splash screen, and checks again after a moment in case the app moves itself.
- Apps that are missing, not responding or running as administrator are listed afterwards. The rest of the layout is still restored.
- Monitors are recognized by their hardware identity. If one is unplugged or has a different size or scale, its windows are resized to fit another monitor and kept on screen.
- The last restore can be undone from the palette. Apps it opened stay open, because closing them could lose your work.
- Triggers react when an app starts, not when a program that is already running opens another window.

## Projects, routines and shared setups

- To turn a workspace into a project, choose **Edit** on it. Undoing the restore also brings back the earlier wallpaper, accent color and sound output. Files and websites stay open.
- To teach a routine, choose **Teach a routine**, do it, then open the palette and choose **Finish the routine**. Orbit compares your windows before and after, and notes the documents Windows lists as recent and what you opened through Orbit. It does not record clicks or typing, and it cannot see websites you open in the browser yourself. You can edit the result.
- To share, choose the share button on a workspace. The `.orbit` file holds its name, app names, window places, websites and the accent color. It has no file paths, folders, window titles or device names. Website addresses go in whole, so check them for anything private first.
- Opening someone's setup shows what is in it before anything is added. A setup can only name apps and web addresses. It cannot carry a program or command line.
- Windows has no official way for a program to switch the sound output, so Orbit uses the unofficial one that other audio switchers use.

### Known limits

- Windows does not let a normal program move windows of programs running as administrator.
- Only windows on the current virtual desktop are saved.
- Browser tabs are not saved. The browser's own "continue where you left off" setting covers that.
- Orbit cannot be read by screen readers yet.
- The program is not code-signed, so Windows SmartScreen may warn the first time.

## The AI helper

It uses Claude through Anthropic's API, with an API key you add yourself in settings. Anthropic bills each request to your account. Type a request in the palette and choose **Ask AI**, or start with `?`.

It can open apps and websites, move and minimize windows, save and restore workspaces, go back in time, add triggers and change Orbit's look. It cannot close windows, delete anything or change Windows settings.

Each question sends your message, which apps are open and where, monitor sizes, and the names of your installed apps and workspaces. Window titles are sent only if you allow it. File contents and the time machine are never sent. Anthropic's API terms decide how long it keeps them. The key is encrypted with your Windows account and is sent only to `api.anthropic.com`.

## Your data

Everything is in `%APPDATA%\Orbit` as JSON, and nothing leaves your PC unless you turn on the AI helper. Workspaces and the time machine include window titles and the command lines of saved apps. Command lines that look like they hold a password, a token or a web address are left out. The time machine leaves out the titles of private browser windows, forgets everything after 7 days, and can be cleared or turned off in settings. If a file is damaged, Orbit uses the previous copy.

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

## License

MIT. See `LICENSE`.
