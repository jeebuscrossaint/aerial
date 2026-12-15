# aerial

Apple TV aerial videos as an idle screensaver on Hyprland, like macOS's Aerial.
Day clips from 07:00 to 19:00, night clips after, no repeats until all of a kind
have played. Any key or click stops it.

```sh
cargo install --path .  # aerial and aerial-lock, to ~/.cargo/bin
aerial fetch            # download all 78 clips (~25 GB); `aerial fetch 10` for fewer
aerial start            # try it; any key or click stops it
aerial lock             # lock the screen with an aerial playing behind the clock
```

Downloaded clips play from disk. With none downloaded for the time of day, it
streams from Apple instead. An interrupted `fetch` resumes where it stopped.

## Hyprland

`hyprland.lua`: put the player on its own special workspace, fullscreen, so the
layout underneath never moves.

```lua
hl.window_rule({ name = "aerial", match = { class = "^aerial$" },
	workspace = "special:aerial", fullscreen = true, no_anim = true })
```

`hypridle.conf`: start before the lock, stop on any input.

```
listener {
    timeout = 240
    on-timeout = aerial start
    on-resume = aerial stop
}
```

## aerial-lock

`aerial lock` runs `aerial-lock`, a macOS-style screen locker (in
`src/bin/aerial-lock/`) that plays the clip inside the lock itself: date, big clock, name and
a password pill over the video. It locks through ext-session-lock-v1, so the
compositor keeps the session locked if it ever dies, and only a PAM success
unlocks (the `hyprlock` PAM service). Point hypridle's `lock_cmd` at it:

```
general {
    lock_cmd = pidof hyprlock aerial-lock || aerial lock
}
```

Building needs Rust, libmpv, PAM and SF Pro (`apple-fonts`); running needs
`mpv` and `curl`. The video list, input bindings, mpv script and Apple's root
certificate are built into `aerial`.

## Notes

- Each 4K clip is about 270 MB; the full set is about 26 GB in `~/.cache/aerial`.
- `sylvan.apple.com` is signed by Apple Root CA, which is not in the usual
  trust store. Downloads are verified against `apple-root-ca.pem`, Apple's root
  from https://www.apple.com/appleca/AppleIncRootCertificate.cer
  (SHA-256 `B0:B1:73:0E:CB:C7:FF:45:05:14:2C:49:F1:29:5E:6E:DA:6B:CA:ED:7E:2C:68:C5:BE:91:B5:A1:10:01:F0:24`).
- The video list is from [graysky2/xscreensaver-aerial](https://github.com/graysky2/xscreensaver-aerial)
  (MIT). The videos are Apple's.
