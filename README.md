# Church Show

Church Show is presentation software for churches, for Mac and Windows. You plan a service as one list of lyrics,
Bible verses, sermon slides, pictures and videos, then one person clicks through it live.

Church Show is in alpha, and features still change between versions. Run through your service before people arrive.

![Church Show with a Sunday service open: the lyrics to Amazing Grace, with the current and next slides on the right](docs/screenshots/show.png)

## Download

Get the newest installer from the [Releases page](https://github.com/rfischer1984/church-show/releases).

- **Mac with Apple silicon.** Open the `.dmg` file and drag Church Show to Applications. The app isn't
  notarized by Apple yet, so macOS blocks it the first time. Go to System Settings → Privacy & Security and click Open Anyway.
- **Windows 10 or 11.** Run the `Setup.exe` file. It isn't signed yet, so Windows may show a blue warning. Click More
  info, then Run anyway.

These installers don't check for updates. Come back to the Releases page for new versions. The
[changelog](CHANGELOG.md) lists what changed in each one.

## Features

- **Service planning.** A service is split into sections such as Pre-Service, Worship and Message. Drag items to reorder
  them. Right-click a slide, a group or a section for more actions. Changes to a service can be undone.
- **Song lyrics.** Paste the words and Church Show splits them into slides. Drop a picture on a verse to use it behind
  that verse or the whole song.
- **Bible verses.** Type a reference such as John 3:16 to get its slides. The King James Version is built in, and you can
  import others.
- **Sermon slides.** Build them in the slide editor, or import PowerPoint and Keynote files.
- **Stage display.** A separate screen for the band and the pastor, with the current and next words, notes and a clock.
- **Phone remote.** Change slides from a phone or tablet on the same network, protected by a PIN.
- **Live stream.** Send slides to streaming software over NDI, with a separate template such as a lower third.

## Different screens, different content

A lane is a group of screens with its own list of items. Give the lobby TV a lane, and it can loop a welcome slide and
this week's announcements while the front screens show the song. A lane runs on its own, so the operator only clicks
through the main screens.

![The Lobby lane during Worship, with a Welcome picture and a This Week picture lined up](docs/screenshots/lanes.png)

## Look up a passage during the service

Type a reference to see the passage as slides, one verse at a time. Show it right away, or add it to the service.

![Psalm 23 looked up at the bottom, and as slides in the Message part of the service](docs/screenshots/scripture.png)

## Add text to a picture

Select a picture in the service and click Edit to add a text box and set its font, size and color. Church Show edits a
copy that belongs to the service, so the picture in your library doesn't change.

![Edit open on a sunrise picture, with a text box that says Welcome to church](docs/screenshots/edit.png)

## Build from source

Church Show is written in Rust, and its interface uses [Slint](https://slint.dev).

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
[docs/THIRD_PARTY.md](docs/THIRD_PARTY.md) says where each library comes from.

### Packaging

- Mac app and disk image: `zsh tools/package-macos.sh`
- Windows app, cross-built on a Mac: `zsh tools/package-windows-installers.sh`
- Both installers for the Releases page, without update checks: `zsh tools/package-github.sh`
- Windows app, built on Windows: `tools\windows\package-windows.ps1`

## Sync and updates

Church Show works on one computer with no account and no server. To sync libraries between computers or use Team
Libraries, run [Church Show Sync](https://github.com/rfischer1984/church-show-sync) on a server of your own. Church Show
lists the servers on your network when it first opens. You can pick one, type an address or skip that step. To add, change or remove the server later,
go to Settings → Account. No build includes a server address.

Automatic updates come only in official builds. A build from this repository doesn't check for updates. Get
new versions from this repository's Releases page.

Official builds get the update server's address from `tools/release-servers.sh` when they're built. Git
ignores that file. To make builds that update from your own server, copy `tools/release-servers.example.sh`
to `tools/release-servers.sh` and fill it in.

## Contributing

Bug reports and pull requests are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md), and follow the
[code of conduct](CODE_OF_CONDUCT.md). Report security problems privately, as [SECURITY.md](SECURITY.md) explains.

## License

Church Show is free software: you can share it and change it under the terms of the GNU General Public
License, version 3 or (at your option) any later version. See [LICENSE](LICENSE). Church Show comes with no
warranty.

Third-party fonts, the Bible text and libraries keep their own licenses, listed in
[docs/THIRD_PARTY.md](docs/THIRD_PARTY.md).
