# Supercode desktop artwork

The app icon master is [`public/supercode.svg`](../../public/supercode.svg). It
uses Supercode's blue terminal chevron and a light cursor on a dark tile, with a
subtle border that keeps the silhouette visible on both light and dark desktops.
The frontend splash and transcript use the 1024 px export `public/supercode.png`.

From `packages/gui`, regenerate the desktop icon sizes and containers with:

```sh
bun run tauri icon public/supercode.svg --output src-tauri/icons
```

Keep the desktop PNG, ICO, and ICNS outputs. The generator also creates Android
and iOS folders, which are not used by this desktop application.

The Windows installer sidebar has its own vector master. With ImageMagick installed:

```sh
magick -background none src-tauri/icons/installer-sidebar.svg -alpha off -type TrueColor -depth 8 BMP3:src-tauri/icons/installer-sidebar.bmp
```

The macOS application ships `icon.icns`. The editable Icon Composer source in
`../macos/AppIcon.icon` uses the same foreground mark with its own dark background;
no compiled asset catalog is required by the application bundle.
