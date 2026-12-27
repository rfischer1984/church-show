# Security

Churches run this app during services, and it opens a page on the church's network for phones. Please report security problems privately so there's time to fix them before others learn about them.

## Report a problem

Open this repository's Security tab and choose **Report a vulnerability**. Only the maintainers can see the report.

Include:

- The version, from Settings → About, and whether it's a Mac or a Windows PC.
- What someone could do with the problem.
- The steps to make it happen.

Test only on your own computers and network. Don't include passwords or anyone's real data.

This is a small volunteer project, so a reply may take a few days. You'll be named in the release notes for the fix if you want to be.

For a problem in the sync server, report it to [Church Show Sync](https://github.com/rfischer1984/church-show-sync/security).

## Use the Remote safely

The Remote, stage display and lyrics pages use plain HTTP on your own network. Someone on the same Wi-Fi with the right tools could read what's sent, including the PIN. Put the Church Show computer and the team's phones on a Wi-Fi network that guests don't use, and don't open the Remote to the internet.

## Who can read your files

A sync server keeps your library so your computers can share it. The connection to it is encrypted, but whoever runs the server can read the files on it. Sign in only to a server run by someone you trust.

## Versions

Only the newest version gets security fixes.
