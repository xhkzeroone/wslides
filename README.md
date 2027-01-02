# WSlides

Windows 11 style wallpaper slideshow for Linux (KDE Plasma first), built on
[`w11ui`](https://github.com/xhkzeroone/w11ui) + egui. Pictures come from
[WallpapersWide.com](https://wallpaperswide.com). A rewrite of
[WallSlides](https://github.com/HuynhBio/WALLSLIDES) in the W11 design language of the w11ui apps.

```sh
git clone --recursive https://github.com/xhkzeroone/wslides.git   # w11ui is a submodule
cd wslides
cargo run --release              # open the window (starts the background service)
./install.sh                     # install for this user (~/.local/bin, menu entry, icon)
```

In an existing clone, `git submodule update --init` fetches `w11ui/`.

## Features
- The frame of the w11ui apps without tabs: one row at the top with the commands (Next, Open,
  Show on site, ⋯ for the rest of the menus, the pane's button), no menu bar in the window
  (Plasma's Global Menu has File, Wallpaper, View, Help when it is shown), status bar. The body shows the wallpaper on
  the desktop and the next one; the pane "Source" on the right (Alt+P) has what the pictures are and
  when they change. What need not be on screen (fit, start at sign-in, language) is in ⋯.
  Every change applies at once, there is no Save button.
- Sources: top rated, latest, random, one of the 27 categories, or the favorites of a
  WallpapersWide user. Resolution of the largest screen, or a fixed one.
- Fill, fit, stretch, center or tile. Change every 5 minutes … 1 day, or only on request.
- The next picture is always downloaded ahead, so "Next wallpaper" is instant. A picture is never
  shown twice (`history.bin`, FNV-1a hashes, compatible with WallSlides 0.0.1); when every picture
  of a page was seen the next feed page is used.
- When the site's daily limit is reached or there is no network, a picture downloaded earlier is
  shown (the last 40 are kept), with an info bar that says why.
- Background service with a tray icon (StatusNotifierItem): left click opens the window, middle
  click shows the next picture, right click: Next wallpaper, Open WSlides, Change automatically,
  Open picture folder, View on WallpapersWide, Quit. Closing the window keeps it running.
- Start when I sign in (`~/.config/autostart/wslides.desktop`).
- Plasma (`plasma-apply-wallpaperimage`), GNOME / Cinnamon (`gsettings`), XFCE (`xfconf-query`),
  Sway / Hyprland / Niri (`swww`, else `swaybg`), other X11 window managers (`feh`).
- KDE accent color, light and dark theme, window buttons as KDE's decoration has them.
- English and Vietnamese.

## Command line

```text
wslides              open the window (starts the background service with its tray icon)
wslides --daemon     run the background service: timer, downloads, tray icon
wslides --next       show the next wallpaper now
wslides --reload     make the service read the settings again
wslides --quit       stop the service
wslides --print-url  print the feed address of the current settings
wslides --tile       write the live tile of the wdock Start screen (the dock runs it)
```

| Keys | |
|---|---|
| F5 | Next wallpaper |
| Alt+P | Show or hide the pane "Source" |
| F1 | About |
| Ctrl+W | Close the window (the service keeps running) |
| Ctrl+Q | Quit WSlides (the service too) |

## Files

| | |
|---|---|
| `~/.config/wslides/settings.json` | settings (read once from WallSlides' `~/.config/wallslides/config.ini` if there is no file yet) |
| `~/.cache/wslides/pool/` | downloaded pictures, `<slug>-<W>x<H>.jpg` |
| `~/.cache/wslides/history.bin` | pictures already shown |
| `~/.cache/wslides/state.json` | what the service does, read by the window |
| `$XDG_RUNTIME_DIR/wslides/daemon.socket` | commands to the service |

## License

Copyright (C) 2026 hong.kim

This program is free software: you can redistribute it and/or modify it under the terms of the
GNU General Public License as published by the Free Software Foundation, either version 3 of the
License, or (at your option) any later version. See [LICENSE](LICENSE).
