# aerial

Apple TV aerial videos as an idle screensaver on Hyprland, like macOS's Aerial.
Day clips from 07:00 to 19:00, night clips after, no repeats until all of a kind
have played. Clips stream from Apple the first time and are cached for next time.

```sh
make install            # to ~/.local; PREFIX=/usr/local for system-wide
aerial fetch 4          # optional: cache a few clips for offline/instant start
```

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

## Notes

- Each 4K clip is about 270 MB. `AERIAL_CACHE_MAX` (default 8) caps the cache
  in `~/.cache/aerial`.
- `sylvan.apple.com` is signed by Apple Root CA, which is not in the usual
  trust store. Downloads are verified against `apple-root-ca.pem`, Apple's root
  from https://www.apple.com/appleca/AppleIncRootCertificate.cer
  (SHA-256 `B0:B1:73:0E:CB:C7:FF:45:05:14:2C:49:F1:29:5E:6E:DA:6B:CA:ED:7E:2C:68:C5:BE:91:B5:A1:10:01:F0:24`).
- The video list is from [graysky2/xscreensaver-aerial](https://github.com/graysky2/xscreensaver-aerial)
  (MIT). The videos are Apple's.
