# Sermocino

A Twitch bot for Windows that runs on your own PC. Open it when you go live, close it when you're done.

Sermocino is in early development. There is no download yet; an installer will come with the first release.

## What it does today

- **Tray app.** Lives in the system tray, and the tooltip shows how many viewers it knows. Closing the window keeps it running; **Quit** in the tray menu stops it.
- **One copy at a time.** Opening Sermocino again brings back the window that's already running.
- **Status window.** Shows your viewers, total points, timers and where your data is kept.

## Requirements

- Windows 11

## Where your data lives

| What | Where |
| --- | --- |
| Database | `%APPDATA%\Sermocino\sermocino.db` |
| Logs (one file a day, 14 days kept) | `%LOCALAPPDATA%\Sermocino\logs\` |
