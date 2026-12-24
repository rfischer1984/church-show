# Contributing

You don't need to write code to help. A clear bug report is useful, and so is telling us how your church runs its screens.

## Report a bug or suggest a change

Open an issue and pick the form that fits. Leave out passwords, people's names, email addresses and your server's address. Check screenshots for them too.

Don't open an issue for a security problem. Follow [SECURITY.md](SECURITY.md).

Problems with accounts, syncing or teams may come from the sync server. If you're not sure, report them here.

## Send a change

Open an issue before you start on anything larger than a small fix. The maintainer can then tell you whether it fits the project before you spend time on it.

1. Fork this repository on GitHub. A fork is your own copy.
2. Make a branch in your fork.
3. Make your change. Keep one pull request to one subject.
4. Add a test when you change how something works.
5. Run the checks below.
6. Open a pull request and fill in the form.

GitHub runs the tests on every pull request. The maintainer reviews the change and may ask for edits. Only the maintainer can merge it, and only the maintainer makes releases.

## Run it on your computer

You need Rust from [rustup.rs](https://rustup.rs). On a Mac, install Apple's command line tools with `xcode-select --install`. On Windows, install the C++ build tools that rustup asks for.

```sh
cargo run --release --features native-workspace --bin present -- --native
```

The first build takes several minutes.

If you already use Church Show on that computer, the copy you build opens the same library. Use another computer or another user account, so a mistake can't touch your church's services.

## Checks

```sh
cargo test --release --features native-workspace
```

Then try your change in the app. Things that change what's on a screen need a look on a real second display.

- The same code runs on Mac and Windows. Put code for only one of them behind `#[cfg(windows)]` or `#[cfg(target_os = "macos")]`. If you can test on only one, say so in the pull request.
- The code isn't formatted with `cargo fmt`. Don't run it on whole files, because it hides your change among thousands of others.
- Files made by older versions must still open. Services, presentations and settings are saved on people's computers.

## Find your way around

- `src/` holds what every part uses: slides, scripture, themes, drawing and video.
- `src/bin/present/` is the app. `native/` is its window, written in [Slint](https://slint.dev) and Rust.
- `src/bin/present/web/` has the pages for phones: the Remote, the stage display and the lyrics. `workspace.html` there is the older workspace. New features go in `native/`.
- `docs/` explains how the larger parts work. Start with [docs/screen-lanes.md](docs/screen-lanes.md) and [docs/NETWORK.md](docs/NETWORK.md).
- [GLOSSARY.md](GLOSSARY.md) gives the words the app uses.

Older code and settings use the app's first name, OpenPresenter. Leave those names alone, because saved files and other computers depend on them.

## What to keep in mind

Someone runs this app live, in front of a full room. A change that could freeze the app, blank a screen or lose a service won't be merged, however useful it is.

Write what people read on screen in plain, short sentences. An error says what went wrong and what to do next.

## AI tools

You can use AI tools. You are responsible for what you send, so read it, test it and be ready to explain it.

## License

You keep the copyright to your work. By sending a change, you agree to share it under this project's license, the [GNU GPL, version 3 or later](LICENSE). Only send work that you have the right to share. That includes pictures, fonts, song words and Bible translations.
