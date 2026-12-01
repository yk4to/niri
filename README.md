> [!IMPORTANT]
> **This is a personal fork of [niri](https://github.com/niri-wm/niri), not the official project.**
> Please do not report problems with this fork to upstream niri.

## About this fork

This fork adds window rules and an output setting that upstream niri does not have yet.
Each one lives on its own branch based on a niri release, and `integration` merges them all; it is the branch to build.

| Branch | Adds |
| --- | --- |
| `feat/window-scale-factor` | [`scale-factor`](#scale-factor) |
| `feat/keep-aspect-ratio` | [`keep-aspect-ratio`](#keep-aspect-ratio) |
| `feat/remember-floating-position` | [`remember-floating-position`](#remember-floating-position) |
| `feat/sticky-floating` | [`sticky`](#sticky) |
| `feat/focus-on-click` | [`focus-on-click`](#focus-on-click) |
| `feat/corner-radius-exponent` | [`geometry-corner-radius-exponent`](#geometry-corner-radius-exponent) |
| `feat/continuous-corners` | [`geometry-corner-radius-exponent "continuous"`](#continuous-corners) |
| `feat/output-color` | [`color-correction`](#color-correction) |

All branches are based on niri **v26.04**, except `feat/continuous-corners`, which builds on `feat/corner-radius-exponent`.
On a new niri release, every feature branch is rebased onto it and `integration` is rebuilt from scratch, so expect force pushes.

### `scale-factor`

A [window rule](docs/wiki/Configuration:-Window-Rules.md#scale-factor) that draws a window's contents larger or smaller than its output's scale, while the window keeps its size in the layout.
It exists to bring GTK 4 / libadwaita apps, whose paddings and icons are larger than macOS's, down to macOS proportions.

```kdl
window-rule {
    match app-id=r#"^org\.gnome\."#

    scale-factor 0.886
}
```

The window is told a size divided by the factor and a fractional scale multiplied by it, so it renders straight at the final size: text stays sharp instead of being resampled.

- **Handled:** rendering (popups, subsurfaces, open/close animations, screenshots and screencasts), `clip-to-geometry` and `geometry-corner-radius`, input hit-testing, pointer and touch drags, relative pointer motion, popup placement, drag-and-drop icons, the Alt-Tab switcher, and moving windows between outputs with different scales.
- **Not affected:** layer-shell surfaces (bars, launchers, notifications), and niri's own borders, focus rings, shadows and cursor.
- **Not tested yet:** touch input, input method popups, moving windows between real monitors, and Xwayland windows.
- **Text size:** the factor shrinks text too. To keep text the same size, raise the app's font size by `1 / scale-factor` (for GTK 4, a `gtk.css` rule such as `window { font-size: 11pt; }`).

### `keep-aspect-ratio`

A [window rule](docs/wiki/Configuration:-Window-Rules.md#keep-aspect-ratio) that keeps a floating window's aspect ratio while it is resized with the mouse, so picture-in-picture videos get no black bars.
Upstream discussions: [#2462](https://github.com/niri-wm/niri/discussions/2462), [#2988](https://github.com/niri-wm/niri/discussions/2988).
The implementation comes from [etrobert/setup#1797](https://github.com/etrobert/setup/pull/1797).

```kdl
window-rule {
    match app-id="firefox$" title="^Picture-in-Picture$"

    keep-aspect-ratio true
}
```

### `remember-floating-position`

A [window rule](docs/wiki/Configuration:-Window-Rules.md#remember-floating-position) that opens a floating window where the last one with the same app ID and title was closed, so a picture-in-picture moved aside stays there for the next video.
The position is kept from the nearest corner of the working area, so a window of another size stays in that corner.
It is kept in memory only.

```kdl
window-rule {
    match app-id="firefox$" title="^Picture-in-Picture$"

    open-floating true
    remember-floating-position true
}
```

### `sticky`

A [window rule](docs/wiki/Configuration:-Window-Rules.md#sticky) that keeps a floating window on screen across workspace switches, like picture-in-picture on macOS.
Upstream issue: [#932](https://github.com/niri-wm/niri/issues/932).

The window moves to the active workspace whenever that changes, and while the workspaces slide it is drawn and hit-tested at a fixed place on top of them, so it never moves on screen.
In the overview it shows on the active workspace.

```kdl
window-rule {
    match app-id="firefox$" title="^Picture-in-Picture$"

    open-floating true
    sticky true
}
```

### `focus-on-click`

A [window rule](docs/wiki/Configuration:-Window-Rules.md#focus-on-click) that, set to `false`, lets you click a window without focusing it, so keyboard focus stays on the window you were using after pausing or moving a picture-in-picture video.
The click still reaches the window; tapping, tablet pens, Mod+mouse moves and resizes, and focus-follows-mouse don't focus it either.

```kdl
window-rule {
    match app-id="firefox$" title="^Picture-in-Picture$"

    open-focused false
    focus-on-click false
}
```

### `geometry-corner-radius-exponent`

A [window rule](docs/wiki/Configuration:-Window-Rules.md#geometry-corner-radius-exponent) that makes rounded corners superellipses (`x^n + y^n = 1`), so they ease into the edges like macOS's continuous corners instead of being circular arcs.
It is upstream pull request [#4006](https://github.com/niri-wm/niri/pull/4006), ported to v26.04; in `integration` it also applies to windows with a `scale-factor` rule.

```kdl
window-rule {
    geometry-corner-radius 20
    geometry-corner-radius-exponent 4
    clip-to-geometry true
}
```

### Continuous corners

`geometry-corner-radius-exponent "continuous"` rounds corners with Apple's continuous-corner curve instead of a superellipse: the path [PaintCode reverse-engineered from iOS 7](https://www.paintcodeapp.com/blogpost/code-for-ios-7-rounded-rectangles), which macOS windows use too.
The curve eases into the edges over 1.528 times the radius, and like Apple, the radius shrinks to fit small windows.
The radius is the one Apple uses, so 20 matches a macOS window.

```kdl
window-rule {
    geometry-corner-radius 20
    geometry-corner-radius-exponent "continuous"
    clip-to-geometry true
}
```

### `color-correction`

An [output setting](docs/wiki/Configuration:-Outputs.md#color-correction) that corrects the oversaturation of wide-gamut monitors without a usable sRGB mode, like Windows' novideo_srgb.
It converts the sRGB image niri renders into the display's native primaries with the CRTC's `DEGAMMA_LUT`, `CTM` and `GAMMA_LUT`, and works only on the TTY backend.

The primaries come from the EDID, and each can be overridden with measured values, since EDIDs are often inaccurate.
The input and display transfer functions are set separately, and ramps from gamma tools like wlsunset still apply on top.
niri checks the change with a test-only atomic commit first; if the driver rejects it, it logs a warning and leaves the output uncorrected.

```kdl
output "DP-1" {
    color-correction {
        input-transfer "gamma2.2"
        // Measured values override the EDID.
        red x=0.680 y=0.320
    }
}
```

### Using it with Nix

Override nixpkgs' `niri` to reuse its packaging.
Pin `version` and `cargoHash` to this fork's, or the build breaks once nixpkgs moves to a newer niri:

```nix
# inputs.niri-src = { url = "github:yk4to/niri/integration"; flake = false; };
niri = prev.niri.overrideAttrs {
  version = "26.04";
  src = inputs.niri-src;
  cargoHash = "sha256-gfnalA3qI3a9h3PvsxgQLCrzapfjLLkxhTMJpwRh+ro=";
};
```

The rest of this README is upstream's.

---

<h1 align="center"><img alt="niri" src="https://github.com/user-attachments/assets/07d05cd0-d5dc-4a28-9a35-51bae8f119a0"></h1>
<p align="center">A scrollable-tiling Wayland compositor.</p>
<p align="center">
    <a href="https://matrix.to/#/#niri:matrix.org"><img alt="Matrix" src="https://img.shields.io/badge/matrix-%23niri-blue?logo=matrix"></a>
    <a href="https://github.com/niri-wm/niri/blob/main/LICENSE"><img alt="GitHub License" src="https://img.shields.io/github/license/niri-wm/niri"></a>
    <a href="https://github.com/niri-wm/niri/releases"><img alt="GitHub Release" src="https://img.shields.io/github/v/release/niri-wm/niri?logo=github"></a>
</p>

<p align="center">
    <a href="https://niri-wm.github.io/niri/Getting-Started.html">Getting Started</a> | <a href="https://niri-wm.github.io/niri/Configuration%3A-Introduction.html">Configuration</a> | <a href="https://github.com/niri-wm/niri/discussions/325">Setup&nbsp;Showcase</a>
</p>

<img width="1280" height="720" alt="niri with a few windows open" src="https://github.com/user-attachments/assets/dea5909e-1859-4aaa-9d88-d37f9663e00b" />

## About

Windows are arranged in columns on an infinite strip going to the right.
Opening a new window never causes existing windows to resize.

Every monitor has its own separate window strip.
Windows can never "overflow" onto an adjacent monitor.

Workspaces are dynamic and arranged vertically.
Every monitor has an independent set of workspaces, and there's always one empty workspace present all the way down.

The workspace arrangement is preserved across disconnecting and connecting monitors where it makes sense.
When a monitor disconnects, its workspaces will move to another monitor, but upon reconnection they will move back to the original monitor.

## Features

- Built from the ground up for scrollable tiling
- [Dynamic workspaces](https://niri-wm.github.io/niri/Workspaces.html) like in GNOME
- An [Overview](https://github.com/user-attachments/assets/379a5d1f-acdb-4c11-b36c-e85fd91f0995) that zooms out workspaces and windows
- Built-in screenshot UI
- Monitor and window screencasting through xdg-desktop-portal-gnome
    - You can [block out](https://niri-wm.github.io/niri/Configuration%3A-Window-Rules.html#block-out-from) sensitive windows from screencasts
    - [Dynamic cast target](https://niri-wm.github.io/niri/Screencasting.html#dynamic-screencast-target) that can change what it shows on the go
- [Touchpad](https://github.com/niri-wm/niri/assets/1794388/946a910e-9bec-4cd1-a923-4a9421707515) and [mouse](https://github.com/niri-wm/niri/assets/1794388/8464e65d-4bf2-44fa-8c8e-5883355bd000) gestures
- Group windows into [tabs](https://niri-wm.github.io/niri/Tabs.html)
- Configurable layout: gaps, borders, struts, window sizes
- [Gradient borders](https://niri-wm.github.io/niri/Configuration%3A-Layout.html#gradients) with Oklab and Oklch support
- [Background blur](https://niri-wm.github.io/niri/Window-Effects.html) for windows and layer-shell surfaces
- [Animations](https://github.com/niri-wm/niri/assets/1794388/ce178da2-af9e-4c51-876f-8709c241d95e) with support for [custom shaders](https://github.com/niri-wm/niri/assets/1794388/27a238d6-0a22-4692-b794-30dc7a626fad)
- Live-reloading config
- Works with [screen readers](https://niri-wm.github.io/niri/Accessibility.html)

## Video Demo

https://github.com/niri-wm/niri/assets/1794388/bce834b0-f205-434e-a027-b373495f9729

Also check out this video from Brodie Robertson that showcases a lot of the niri functionality: [Niri Is My New Favorite Wayland Compositor](https://youtu.be/DeYx2exm04M)

## Status

Niri is stable for day-to-day use and does most things expected of a Wayland compositor.
Many people are daily-driving niri, and are happy to help in our [Matrix channel].

Give it a try!
Follow the instructions on the [Getting Started](https://niri-wm.github.io/niri/Getting-Started.html) page.
Grab a desktop shell like [DankMaterialShell] or [Noctalia] (or build a more traditional setup): niri by itself is not a complete desktop environment.
Also check out [awesome-niri], a list of niri-related links and projects.

Here are some points you may have questions about:

- **Multi-monitor**: yes, a core part of the design from the very start. Mixed DPI works.
- **Fractional scaling**: yes, plus all niri UI stays pixel-perfect.
- **NVIDIA**: seems to work fine.
- **Floating windows**: yes, starting from niri 25.01.
- **Input devices**: niri supports tablets, touchpads, and touchscreens.
You can map the tablet to a specific monitor, or use [OpenTabletDriver].
We have touchpad gestures, but no touchscreen gestures yet.
- **Wlr protocols**: yes, we have most of the important ones like layer-shell, gamma-control, screencopy.
You can check on [wayland.app](https://wayland.app) at the bottom of each protocol's page.
- **Performance**: while I run niri on beefy machines, I try to stay conscious of performance.
I've seen someone use it fine on an Eee PC 900 from 2008, of all things.
- **Xwayland**: [integrated](https://niri-wm.github.io/niri/Xwayland.html#using-xwayland-satellite) via xwayland-satellite starting from niri 25.08.

## Media

[niri: Making a Wayland compositor in Rust](https://youtu.be/Kmz8ODolnDg?list=PLRdS-n5seLRqrmWDQY4KDqtRMfIwU0U3T) · *December 2024*

My talk from the 2024 Moscow RustCon about niri, and how I do randomized property testing and profiling, and measure input latency.
The talk is in Russian, but I prepared full English subtitles that you can find in YouTube's subtitle language selector.

[An interview with Ivan, the developer behind Niri](https://www.trommelspeicher.de/podcast/special_the_developer_behind_niri) · *June 2025*

An interview by a German tech podcast Das Triumvirat (in English).
We talk about niri development and history, and my experience building and maintaining niri.

[A tour of the niri scrolling-tiling Wayland compositor](https://lwn.net/Articles/1025866/) · *July 2025*

An LWN article with a nice overview and introduction to niri.

## Contributing

If you'd like to help with niri, there are plenty of both coding- and non-coding-related ways to do so.
See [CONTRIBUTING.md](https://github.com/niri-wm/niri/blob/main/CONTRIBUTING.md) for an overview.

## Inspiration

Niri is heavily inspired by [PaperWM] which implements scrollable tiling on top of GNOME Shell.

One of the reasons that prompted me to try writing my own compositor is being able to properly separate the monitors.
Being a GNOME Shell extension, PaperWM has to work against Shell's global window coordinate space to prevent windows from overflowing.

## Tile Scrollably Elsewhere

Here are some other projects which implement a similar workflow:

- [PaperWM]: scrollable tiling on top of GNOME Shell.
- [karousel]: scrollable tiling on top of KDE.
- [scroll](https://github.com/dawsers/scroll) and [papersway]: scrollable tiling on top of sway/i3.
- Hyprland has a built-in [scrolling layout](https://wiki.hypr.land/Configuring/Scrolling-Layout/).
- [Paneru] and [PaperWM.spoon]: scrollable tiling on top of macOS.

## Contact

Our main communication channel is a Matrix chat, feel free to join and ask a question: https://matrix.to/#/#niri:matrix.org

We also have a community Discord server: https://discord.gg/vT8Sfjy7sx

[PaperWM]: https://github.com/paperwm/PaperWM
[waybar]: https://github.com/Alexays/Waybar
[fuzzel]: https://codeberg.org/dnkl/fuzzel
[awesome-niri]: https://github.com/niri-wm/awesome-niri
[karousel]: https://github.com/peterfajdiga/karousel
[papersway]: https://spwhitton.name/tech/code/papersway/
[Paneru]: https://github.com/karinushka/paneru
[PaperWM.spoon]: https://github.com/mogenson/PaperWM.spoon
[Matrix channel]: https://matrix.to/#/#niri:matrix.org
[OpenTabletDriver]: https://opentabletdriver.net/
[DankMaterialShell]: https://danklinux.com/
[Noctalia]: https://noctalia.dev/
