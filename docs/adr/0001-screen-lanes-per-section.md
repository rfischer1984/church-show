# Services give extra screens their own lanes per section

A service needs different screens to show different things at the same time (Pre-Service: trivia on
Main, a giving QR code on the lobby TV, a countdown on the stream), which choosing screens per item
can't express because a section's items still play one after another. So each section can give any
extra screen a **lane** of its own items that runs alongside Main's, on its own timer and never with
the clicker; a screen without a lane shows Main (the live show, which is not itself a screen). Lanes
end with their section unless marked **kept**, so a forgotten setting falls back to showing Main, and
they're stored in the service
itself so they sync and start by themselves.

## Considered Options

- Per-item screen choice only (what presentations already have): rejected, items can't overlap in time.
- Separate screen playlists started by hand: rejected, they wouldn't be planned with the service or start by themselves.
- Lanes that always carry over to later sections: rejected, a stream countdown would stay up through the sermon.

## Revision (2026-11-30)

Per-item screen choice and lanes overlapped inside services and could contradict each other, so in
services lanes became the only routing: service items lose Screens ▸ in favour of Move/Copy to
Lane ▸, and old per-item choices are converted into lanes once. Per-item Screens ▸ stays for
presentations and playlists outside services.
