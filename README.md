# Church Show

Church Show runs the screens at church, from the tech booth, on a Mac or a Windows PC. Lyrics, Bible verses,
sermon slides, pictures and videos all sit in one service, in the order you'll use them. On Sunday morning, one
person clicks through it.

Church Show is in alpha. Things will change between versions, so run through your service before people arrive.

![Church Show with a Sunday service open: the lyrics to Amazing Grace, with the current and next slides on the right](docs/screenshots/show.png)

## Download

Get the newest installer from the [Releases page](https://github.com/rfischer1984/church-show/releases).

- **Mac with Apple silicon.** Open the `.dmg` file and drag Church Show to Applications. Apple hasn't checked this
  app yet, so the Mac blocks it the first time. Go to System Settings → Privacy & Security and click Open Anyway.
- **Windows 10 or 11.** Run the `Setup.exe` file. If Windows shows a blue warning, click More info, then Run anyway.

These installers don't check for updates. Come back to the Releases page for new versions. The
[changelog](CHANGELOG.md) lists what changed in each one.

## What it does

- **Plan the service.** Lay out Pre-Service, Worship, Message and the rest, then drop in what each part needs. If the
  pastor changes the order, drag things around. Right-click a slide, a group or a section for more, and Undo takes
  back a change.
- **Song lyrics.** Paste in the words and Church Show splits them into slides. Drag a picture onto
  a verse to put it behind that verse or the whole song.
- **Bible verses.** Type John 3:16 and it's ready to show. The King James Version is built in, and you can import others.
- **Sermon slides.** Build them in Church Show, or import the PowerPoint or Keynote file you were handed.
- **Stage display.** The band and the pastor see the words, what's next, notes and a clock on their own screen.
- **Phone remote.** Change slides from a phone or tablet on the same network. It needs a PIN, so nobody in the
  pews can take over.
- **Live stream.** Slides go to your streaming software over NDI, and the stream can have its own look, such as lower thirds.

## Different screens, different content

The room needs lyrics. The TV in the lobby doesn't. Give the lobby its own lane and it can run your welcome slide
and this week's announcements while the front screens stay on the song. You still click through the service as usual.

![The Lobby lane during Worship, with a Welcome picture and a This Week picture lined up](docs/screenshots/lanes.png)

## When the pastor adds a verse

Type the reference, and the passage comes up verse by verse. Show it right away, or add it to the service for later.

![Psalm 23 looked up at the bottom, and as slides in the Message part of the service](docs/screenshots/scripture.png)

## Put words on a picture

Click a picture in the service, then Edit. Add a text box, type, and choose the font, size and color. Go back to Show
and the slide in your service has the words. The picture in your library stays as it was.

![Edit open on a sunrise picture, with a text box that says Welcome to church](docs/screenshots/edit.png)

## Building

Church Show is written in Rust, with [Slint](https://slint.dev) for its windows.

1. Install Rust from [rustup.rs](https://rustup.rs).
2. Build and run the app:

   ```bash
   cargo run --release --features native-workspace --bin present -- --native
   ```

3. Run the tests:

   ```bash
   cargo test --release --features native-workspace
   ```

Videos in formats the system player can't open (MKV, WebM, AVI and others) play through libmpv, which
Church Show loads at run time. The packaging scripts in `tools/` bundle it from a `vendor/` folder.
See `docs/THIRD_PARTY.md` for where each library comes from.

### Packaging

- Mac app and disk image: `zsh tools/package-macos.sh`
- Windows app, cross-built on a Mac: `zsh tools/package-windows-installers.sh`
- Both installers for the Releases page, without update checks: `zsh tools/package-github.sh`
- Windows app, built on Windows: `tools\windows\package-windows.ps1`

## Sync and updates

Church Show works fully on one computer with no account. Sync is optional: library sync between computers
and Team libraries need a sync server. Church Show asks for the server's address when it first opens, and you
can skip it. To add, change or remove the server later, go to Settings → Account. The sync server is
[Church Show Sync](https://github.com/rfischer1984/church-show-sync), which you run yourself.

No build has a sync server's address in it. Each person adds their own.

Automatic updates come only in official builds. A build from this repository doesn't check for updates. Get
new versions from this repository's Releases page.

Official builds get the update server's address from `tools/release-servers.sh` when they're built. Git
ignores that file. To make builds that update from your own server, copy `tools/release-servers.example.sh`
to `tools/release-servers.sh` and fill it in.

## Help out

You don't need to write code. A clear bug report helps too. Start with [CONTRIBUTING.md](CONTRIBUTING.md), and please
follow the [code of conduct](CODE_OF_CONDUCT.md). Report security problems privately, as [SECURITY.md](SECURITY.md)
explains.

## License

Church Show is free software: you can share it and change it under the terms of the GNU General Public
License, version 3 or (at your option) any later version. See [LICENSE](LICENSE). Church Show comes with no
warranty.

Third-party fonts, the Bible text and libraries keep their own licenses, listed in
[docs/THIRD_PARTY.md](docs/THIRD_PARTY.md).
