# Quick actions (0.58.0)

Quick actions are buttons you set up for things you do in every service. Each one takes a single press.

## Where
- The buttons are in a row in the live pane, under the On Screen buttons (Black, Clear all).
- Since 0.69.2 the live pane shows only the buttons: no heading, and nothing at all until one is added in
  Settings → Quick Actions. Its "Show in the live pane" switch (`show_quick_actions`, on by default) hides the
  buttons; their shortcuts still work.

## What an action can do
- Show something from the library: a presentation, picture, video or Service Clip.
- Start a countdown.
- Send a stage message typed ahead of time.
- Show an alert typed ahead of time.
- A built-in command: Black, Clear slide, Clear media, Clear audio, Clear all, Next, Previous, Play/Pause audio.
- Show Main or Clear on one screen.

## Setting them up
- Settings → Quick Actions: add, rename, remove, icon, color, move up or down.
- Right-click anything in the library → Add to Quick Actions.

## Shortcuts
- Each action can have one, by the app's shortcut rule: Ctrl/⌘, Alt/⌥ or Shift with a key, or an F-key.
  Plain keys stay with the clicker keys.
- A shortcut that's taken is refused with a message naming what uses it.

## Looks
- Actions that clear or black out screens get a red edge. They don't ask for confirmation, because they have to work with one press during a service.

## Saved
- In this computer's settings (`quick_actions`), like screens. Included in a project export.

## Later
- The phone Remote, Stream Deck, MIDI and OSC (the integrations phase). Actions are plain data so those can run them.
